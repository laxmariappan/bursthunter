//! Adding libraries, and how a library is described to the pages. Keep `resources/js/types/index.ts` in step.

use laravel::prelude::*;
use laravel::time::Timestamp;
use laravel::validation::invalid;
use serde::Serialize;

use crate::actions::batches::PendingRejects;
use crate::actions::libraries::{self, Refusal};
use crate::actions::{batches, scanning};
use crate::http::handlers::home;
use crate::models::{
    Batch, BatchError, BatchStatus, Decision, Group, Library, LibraryError, LibraryKind, LibraryStatus, Photo, Problem,
};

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
    pub async fn of(library: &Library) -> laravel::Result<Self> {
        Ok(Self {
            id: library.id,
            status: library.status,
            progress_done: library.progress_done,
            progress_total: library.progress_total,
            error: library.error.clone(),
            error_kind: library.error_kind,
            stalled: scanning::is_stalled(library).await?,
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
    /// Names exactly the pending rejects: apply is confirmed with it.
    rejects_fingerprint: String,
    /// Of `groups`, those with every photo rejected, which apply leaves alone.
    groups_all_rejected: u64,
}

/// What an apply, and perhaps its undo, did.
#[derive(Serialize)]
pub struct BatchSummary {
    id: i64,
    status: BatchStatus,
    /// Moved or, in Apple Photos, added to the review album.
    files_moved: u64,
    bytes_moved: u64,
    files_failed: u64,
    groups_skipped: u64,
    error: Option<String>,
    error_kind: Option<BatchError>,
    problems: Vec<Problem>,
    /// Names of the albums BurstHunter made.
    albums: Vec<String>,
    created_at: Timestamp,
    undone_at: Option<Timestamp>,
}

impl BatchSummary {
    fn of(batch: Batch) -> Self {
        Self {
            id: batch.id,
            status: batch.status,
            files_moved: batch.files_moved,
            bytes_moved: batch.bytes_moved,
            files_failed: batch.files_failed,
            groups_skipped: batch.groups_skipped,
            error: batch.error,
            error_kind: batch.error_kind,
            problems: batch.problems.0,
            albums: batch.albums.0.into_iter().map(|album| album.name).collect(),
            created_at: batch.created_at,
            undone_at: batch.undone_at,
        }
    }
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
    /// The batch last worked on: its result.
    last_batch: Option<BatchSummary>,
    /// The batch that undo would take back (PRD F10).
    undo_batch: Option<BatchSummary>,
    /// `undo_batch` cannot be undone any more: offer to forget it.
    can_forget_batch: bool,
}

impl LibrarySummary {
    pub async fn of(library: Library) -> laravel::Result<Self> {
        let unmoved = || library.photos().filter(Photo::moved_batch_id.is_null());
        // Read first: whatever is read after it is as new or newer, and apply refuses an older fingerprint.
        let pending = PendingRejects::of(library.id).await?;
        let stats = LibraryStats {
            photos: unmoved().count().await?,
            groups: library.groups().filter(Group::reviewable()).count().await?,
            rejects_pending: pending.count,
            reclaimable_bytes: pending.bytes,
            rejects_fingerprint: pending.fingerprint,
            groups_all_rejected: library
                .groups()
                .filter(
                    Group::reviewable()
                        & Group::photos
                            .count_where(Photo::moved_batch_id.is_null() & Photo::decision.ne(Decision::Reject))
                            .eq(0),
                )
                .count()
                .await?,
        };
        let last_batch = library
            .batches()
            .filter(Batch::dismissed.eq(false))
            .order_by(Batch::updated_at.desc())
            .order_by(Batch::id.desc())
            .first()
            .await?;
        let undo_batch = batches::undoable(&library).await?;
        let can_forget_batch = match &undo_batch {
            Some(batch) if !library.status.is_busy() => batches::is_lost(&library, batch).await?,
            _ => false,
        };

        Ok(Self {
            progress: LibraryProgress::of(&library).await?,
            kind: library.kind,
            burst_gap_secs: library.burst_gap_secs,
            similar_threshold: library.similar_threshold,
            name: library.name,
            path: library.path,
            stats,
            last_batch: last_batch.map(BatchSummary::of),
            undo_batch: undo_batch.map(BatchSummary::of),
            can_forget_batch,
        })
    }
}
