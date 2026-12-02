//! Scanning a library (PRD F2) and regrouping it (S3). Only the engine reads or writes image files.

use std::collections::HashMap;
use std::fs::{File, TryLockError};
use std::io::ErrorKind;
use std::path::Path;
use std::sync::Arc;

use bursthunter_engine::analyze::{AnalyzeError, Options};
use bursthunter_engine::convert::Sips;
use bursthunter_engine::photos_source::PhotosError;
use bursthunter_engine::scan::ScanError;
use bursthunter_engine::source::{ChangeStamp, Outcome, Scanned, Source, SourceError, analyze_source};
use bursthunter_engine::thumbs::{CacheError, ThumbCache};
use laravel::db::Condition;
use laravel::model::{create, update};
use laravel::time::{Dates, ToSpan};
use laravel::{db, task};
use tokio::sync::mpsc;

use crate::actions::{batches, grouping, take_write_lock};
use crate::config::data::DataDir;
use crate::jobs::{RegroupLibrary, ScanLibrary};
use crate::models::{Decision, Library, LibraryError, LibraryKind, LibraryStatus, Photo, ScannedPhoto};

/// Progress is saved after this many photos, and after the last one.
const PROGRESS_EVERY: usize = 20;
/// A busy library that no process works on and nothing has touched for this long has probably lost its job.
const STALLED_AFTER_MINUTES: i64 = 10;
const SAVE_ATTEMPTS: u32 = 5;

/// Held by whoever scans or regroups a library. Freed when dropped, or when the process dies.
pub struct LibraryLock(#[expect(dead_code, reason = "closing the file releases the lock")] File);

impl LibraryLock {
    /// `None` while someone else holds it.
    pub fn try_acquire(library_id: i64) -> laravel::Result<Option<Self>> {
        let config = laravel::config();
        let file = File::create(config.section::<DataDir>().library_lock(library_id))?;
        match file.try_lock() {
            Ok(()) => Ok(Some(Self(file))),
            Err(TryLockError::WouldBlock) => Ok(None),
            Err(TryLockError::Error(error)) => Err(error.into()),
        }
    }
}

/// Whether the library says it is busy but its work seems lost, so that it may be started again.
pub async fn is_stalled(library: &Library) -> laravel::Result<bool> {
    let cutoff = laravel::now().minus(STALLED_AFTER_MINUTES.minutes()).timestamp();
    if !library.status.is_busy() || library.updated_at >= cutoff {
        return Ok(false);
    }
    if library.status.changes_files() && queue_holds_jobs().await? {
        return Ok(false);
    }
    Ok(LibraryLock::try_acquire(library.id)?.is_some())
}

/// Whether any job is waiting or running. An apply or undo can wait for hours behind the scan of another library
/// without a sign of life: as long as the queue holds jobs, one of them may be it.
async fn queue_holds_jobs() -> laravel::Result<bool> {
    let manager = laravel::queue::manager();
    let name = manager.default_connection();
    let config = laravel::config();
    let Some(connection) = config.queue.connections.get(name) else {
        return Ok(false);
    };
    let sizes = manager.sizes(name, connection.queue()).await?;
    Ok(sizes.is_some_and(|sizes| sizes.total() > 0))
}

/// Queues a scan, unless the library is already queued or being worked on. Returns whether it did.
pub async fn start_scan(library: &mut Library) -> laravel::Result<bool> {
    if !claim(library, LibraryStatus::Scanning).await? {
        return Ok(false);
    }
    let job = ScanLibrary {
        library: library.clone(),
    };
    if let Err(error) = job.dispatch().await {
        give_up(library.id).await?;
        return Err(error);
    }
    library.refresh().await?;
    Ok(true)
}

/// Like [`start_scan`], but only groups the stored measurements again, with the library's current settings.
pub async fn start_regroup(library: &mut Library) -> laravel::Result<bool> {
    if !claim(library, LibraryStatus::Grouping).await? {
        return Ok(false);
    }
    queue_regroup(library).await
}

/// Saves new grouping settings (PRD S3) and queues a regroup if there are photos to group. `false`, and nothing
/// changes, while the library is queued or being worked on.
pub async fn change_settings(
    library: &mut Library,
    burst_gap_secs: u32,
    similar_threshold: u32,
) -> laravel::Result<bool> {
    let regroups = library.status.is_busy() || library.photos().exists().await?;
    if regroups && !claim(library, LibraryStatus::Grouping).await? {
        return Ok(false);
    }
    let saved = update!(library {
        burst_gap_secs: burst_gap_secs,
        similar_threshold: similar_threshold
    })
    .await;
    if !regroups {
        saved?;
        return Ok(true);
    }
    if let Err(error) = saved {
        give_up(library.id).await?;
        return Err(error);
    }
    queue_regroup(library).await
}

/// For a library that has just been claimed.
async fn queue_regroup(library: &mut Library) -> laravel::Result<bool> {
    let job = RegroupLibrary {
        library: library.clone(),
    };
    if let Err(error) = job.dispatch().await {
        give_up(library.id).await?;
        return Err(error);
    }
    library.refresh().await?;
    Ok(true)
}

/// Marks the library busy in one statement, so that of two requests only one gets it.
async fn claim(library: &mut Library, status: LibraryStatus) -> laravel::Result<bool> {
    if LibraryLock::try_acquire(library.id)?.is_none() {
        return Ok(false);
    }
    let claimed = update!(Library::query().filter(Library::id.eq(library.id) & claimable().await?) {
        status: status,
        error: None::<String>,
        error_kind: None::<LibraryError>,
        progress_done: 0_u64,
        progress_total: 0_u64,
    })
    .await?;
    library.refresh().await?;
    Ok(claimed == 1)
}

/// Not busy, or busy for so long without a sign of life that the work seems lost. See [`is_stalled`].
pub(crate) async fn claimable() -> laravel::Result<Condition> {
    let cutoff = laravel::now().minus(STALLED_AFTER_MINUTES.minutes()).timestamp();
    let mut lost = Library::updated_at.lt(cutoff);
    if queue_holds_jobs().await? {
        lost &= Library::status.is_not_in([LibraryStatus::Applying, LibraryStatus::Undoing]);
    }
    Ok(Library::status.is_not_in(LibraryStatus::BUSY) | lost)
}

/// Records that the work ended without a result, unless someone else is working on the library by now.
pub async fn give_up(library_id: i64) -> laravel::Result<()> {
    let Some(_lock) = LibraryLock::try_acquire(library_id)? else {
        return Ok(());
    };
    if let Some(mut library) = Library::find(library_id).await?
        && library.status.is_busy()
        && !library.status.changes_files()
    {
        record_failure(&mut library, &Failure::unexpected()).await?;
    }
    Ok(())
}

/// Scans the library, groups it and marks it ready. Problems that a retry would not solve are recorded on the
/// library; anything else is returned.
pub async fn scan(library: &mut Library, lock: LibraryLock) -> laravel::Result<()> {
    update!(library {
        status: LibraryStatus::Scanning,
        error: None::<String>,
        error_kind: None::<LibraryError>,
        progress_done: 0_u64,
        progress_total: 0_u64,
    })
    .await?;
    // Before the rows are read: photos moved by an apply that was cut short must not be taken for gone.
    if !batches::recover(library, None).await? {
        return record_failure(library, &Failure::not_found()).await;
    }

    let previous: HashMap<String, ChangeStamp> = library
        .photos()
        .get()
        .await?
        .iter()
        .map(|photo| (photo.source_key.clone(), photo.change_stamp()))
        .collect();
    let data = laravel::config().section::<DataDir>().clone();
    let (kind, id, path) = (library.kind, library.id, library.path.clone());
    let (progress, mut reports) = mpsc::unbounded_channel();
    // The lock goes with the blocking work, which carries on even if this job is cancelled.
    let work = task::spawn_blocking(move || {
        let result = analyze(kind, Path::new(&path), &data, id, &previous, |done, total| {
            if done % PROGRESS_EVERY == 0 || done == total {
                // Nobody listening only means that the job was cancelled.
                let _ = progress.send((done as u64, total as u64));
            }
        });
        (result, lock)
    });
    while let Some((progress_done, progress_total)) = reports.recv().await {
        if let Err(error) = update!(library {
            progress_done: progress_done,
            progress_total: progress_total
        })
        .await
        {
            tracing::warn!(%error, "could not save the progress of a scan");
        }
    }
    let (result, _lock) = work.await?;

    let scanned = match result {
        Ok(scanned) => scanned,
        Err(failure) => return record_failure(library, &failure).await,
    };
    update!(library {
        status: LibraryStatus::Grouping
    })
    .await?;
    let current = &*library;
    db::transaction_with_attempts(SAVE_ATTEMPTS, async |_tx| {
        take_write_lock().await?;
        save(current, &scanned).await?;
        grouping::regroup(current).await?;
        finish(&mut current.clone(), &scanned).await
    })
    .await?;
    library.refresh().await?;
    Ok(())
}

pub async fn regroup(library: &mut Library, _lock: LibraryLock) -> laravel::Result<()> {
    update!(library {
        status: LibraryStatus::Grouping
    })
    .await?;
    batches::recover(library, None).await?;
    let current = &*library;
    db::transaction_with_attempts(SAVE_ATTEMPTS, async |_tx| {
        take_write_lock().await?;
        grouping::regroup(current).await?;
        let mut ready = current.clone();
        update!(ready {
            status: LibraryStatus::Ready,
            error: None::<String>,
            error_kind: None::<LibraryError>,
        })
        .await?;
        Ok(())
    })
    .await?;
    library.refresh().await?;
    Ok(())
}

/// Blocks: lists the library, analyses what changed and makes thumbnails.
fn analyze(
    kind: LibraryKind,
    root: &Path,
    data: &DataDir,
    library_id: i64,
    previous: &HashMap<String, ChangeStamp>,
    mut on_progress: impl FnMut(usize, usize) + Send,
) -> Result<Scanned, Failure> {
    let mut thumbnails = ThumbCache::open(&data.thumbs(library_id), root)?;
    if let Some(sips) = Sips::find() {
        thumbnails = thumbnails.with_converter(Arc::new(sips));
    }
    let source = match kind {
        LibraryKind::Folder => Source::Folder {
            root: root.to_path_buf(),
        },
        LibraryKind::ApplePhotos => Source::Photos {
            library: root.to_path_buf(),
            cache_dir: data.photos_db_cache(),
        },
    };
    let options = Options {
        thumbnails: Some(thumbnails),
        ..Options::default()
    };
    Ok(analyze_source(&source, previous, &options, |progress| {
        on_progress(progress.done, progress.total)
    })?)
}

/// Brings the photo rows up to date. Rows of moved photos are left exactly as they are, and photos under
/// unreadable folders are not among the gone ones.
async fn save(library: &Library, scanned: &Scanned) -> laravel::Result<()> {
    let mut stored: HashMap<String, Photo> = library
        .photos()
        .get()
        .await?
        .into_iter()
        .map(|photo| (photo.source_key.clone(), photo))
        .collect();

    for result in &scanned.items {
        let existing = stored.remove(&result.item.key);
        if existing.as_ref().is_some_and(|photo| photo.moved_batch_id.is_some()) {
            continue;
        }
        match &result.outcome {
            Outcome::Unchanged => {}
            Outcome::Analyzed(analysis) => {
                let scanned_photo = ScannedPhoto::new(&result.item, analysis)?;
                let Some(mut photo) = existing else {
                    create!(Photo {
                        library: library,
                        ..scanned_photo
                    })
                    .await?;
                    continue;
                };
                // Different content is a different picture: what was decided about the old one is void.
                if photo.content_hash != scanned_photo.content_hash {
                    update!(photo {
                        group_id: None::<i64>,
                        score: None::<f64>,
                        decision: Decision::None,
                    })
                    .await?;
                }
                update!(photo { ..scanned_photo }).await?;
            }
            Outcome::Failed(_) => {
                if let Some(photo) = existing {
                    photo.delete().await?;
                }
            }
        }
    }
    for key in &scanned.gone {
        if let Some(photo) = stored.remove(key)
            && photo.moved_batch_id.is_none()
        {
            photo.delete().await?;
        }
    }
    Ok(())
}

async fn finish(library: &mut Library, scanned: &Scanned) -> laravel::Result<()> {
    let failed = scanned
        .items
        .iter()
        .filter(|result| {
            matches!(&result.outcome, Outcome::Failed(error) if !matches!(error, AnalyzeError::Unsupported(_)))
        })
        .count();
    update!(library {
        status: LibraryStatus::Ready,
        progress_done: library.progress_total,
        not_downloaded_count: scanned.counts.not_downloaded as u64,
        hidden_count: scanned.counts.hidden as u64,
        unsupported_count: scanned.counts.unsupported as u64,
        problem_count: (scanned.counts.problems + failed) as u64,
    })
    .await?;
    Ok(())
}

/// What to tell the user when the system refuses to let BurstHunter read a library (PRD P4).
pub fn permission_denied_message(kind: LibraryKind) -> &'static str {
    match kind {
        LibraryKind::ApplePhotos => {
            "BurstHunter may not read this Photos library. Give Full Disk Access to the terminal or app running \
             BurstHunter in System Settings → Privacy & Security, then retry."
        }
        LibraryKind::Folder => {
            "BurstHunter may not read this library. Allow access in System Settings → Privacy & Security, or change \
             the folder's permissions, then retry."
        }
    }
}

struct Failure {
    kind: LibraryError,
    message: &'static str,
}

impl Failure {
    fn unexpected() -> Self {
        Self {
            kind: LibraryError::Failed,
            message: "The scan stopped unexpectedly. Scan again; the BurstHunter log has the details.",
        }
    }

    fn permission_denied(kind: LibraryKind) -> Self {
        Self {
            kind: LibraryError::PermissionDenied,
            message: permission_denied_message(kind),
        }
    }

    fn not_found() -> Self {
        Self {
            kind: LibraryError::NotFound,
            message: "This library is no longer there. If it is on an external drive, connect it and scan again.",
        }
    }

    fn unsupported(message: &'static str) -> Self {
        Self {
            kind: LibraryError::Unsupported,
            message,
        }
    }
}

impl From<CacheError> for Failure {
    fn from(error: CacheError) -> Self {
        match &error {
            CacheError::Forbidden { .. } => {
                Self::unsupported("BurstHunter keeps its own data inside this folder. Add a more specific folder.")
            }
            CacheError::Io { source, .. } if source.kind() == ErrorKind::PermissionDenied => {
                Self::permission_denied(LibraryKind::Folder)
            }
            CacheError::Io { source, .. } if source.kind() == ErrorKind::NotFound => Self::not_found(),
            CacheError::Io { .. } => {
                tracing::error!(%error, "cannot use the thumbnail cache");
                Self::unexpected()
            }
        }
    }
}

impl From<SourceError> for Failure {
    fn from(error: SourceError) -> Self {
        match &error {
            SourceError::Folder(ScanError::PermissionDenied(_)) => Self::permission_denied(LibraryKind::Folder),
            SourceError::Photos(PhotosError::PermissionDenied { .. }) => {
                Self::permission_denied(LibraryKind::ApplePhotos)
            }
            SourceError::Folder(ScanError::NotFound(_) | ScanError::NotADirectory(_))
            | SourceError::Photos(PhotosError::NotFound(_) | PhotosError::NoDatabase(_)) => Self::not_found(),
            SourceError::Folder(ScanError::PhotosLibrary(_)) => {
                Self::unsupported("This folder is part of a Photos library. Add it as an Apple Photos library.")
            }
            SourceError::ThumbnailsInLibrary(_) => {
                Self::unsupported("BurstHunter keeps its own data inside this folder. Add a more specific folder.")
            }
            SourceError::Photos(
                PhotosError::NotALibrary(_) | PhotosError::NoAssetTable | PhotosError::MissingColumns { .. },
            ) => Self::unsupported("This is not a Photos library that BurstHunter understands."),
            SourceError::Photos(PhotosError::Busy) => Self {
                kind: LibraryError::Busy,
                message: "Photos kept changing its database. Try again when Photos is idle.",
            },
            _ => {
                tracing::error!(%error, "a scan failed");
                Self::unexpected()
            }
        }
    }
}

async fn record_failure(library: &mut Library, failure: &Failure) -> laravel::Result<()> {
    update!(library {
        status: LibraryStatus::Error,
        error: failure.message.to_owned(),
        error_kind: failure.kind,
    })
    .await?;
    Ok(())
}
