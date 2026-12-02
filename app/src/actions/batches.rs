//! Apply and undo (PRD F9, F10, P5, P6): the only code that moves photos or touches albums.
//!
//! - A batch row exists before anything happens, and learns the manifest, or each album, before it is used.
//! - Both run in a queue job that holds the library's lock. Meanwhile the library is `applying` or `undoing`,
//!   and takes no decision, scan or regroup.
//! - A batch still `applying` while its lock is free was cut short: [`recover`] reads from the manifest what
//!   moved. Nothing is moved again without the user asking.
//! - A batch that can no longer be undone stays until the user has it [forgotten](forget).

use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use bursthunter_engine::apply::{self, ApplyError, ApplyReport, Reject, UndoError, UndoReport};
use bursthunter_engine::photos_albums::{
    self, AlbumKind, ApplyFailure, AssetId, CreatedAlbum, Pick as AlbumPick, ScriptError, local_date,
};
use bursthunter_engine::scan::FileEntry;
use bursthunter_engine::serve::{self, LibraryLayout};
use laravel::db::Condition;
use laravel::model::{create, update};
use laravel::{db, task};
use sha2::{Digest, Sha256};
use tokio::sync::{mpsc, oneshot};

use crate::actions::scanning::{self, LibraryLock};
use crate::actions::{grouping, libraries, take_write_lock};
use crate::jobs::{ApplyBatch, UndoBatch};
use crate::models::{Batch, BatchError, BatchStatus, Decision, Library, LibraryKind, LibraryStatus, Photo, Problem};
use crate::services::photos_automation::{PhotosAutomation, Runner};

const SAVE_ATTEMPTS: u32 = 5;
/// Rows changed by one statement.
const ROWS: usize = 500;
/// Failures beyond this many are only counted.
const PROBLEMS_KEPT: usize = 100;

/// Why an apply or undo was not queued. The message is for the user.
#[derive(Debug, thiserror::Error)]
pub enum Refusal {
    #[error("This library is being worked on. Try again when it has finished.")]
    Busy,
    #[error("Scan this library again before applying.")]
    NotReady,
    #[error(
        "Your rejects have changed since this page showed them, so nothing was done. Check them, then confirm again."
    )]
    Changed,
    #[error("Nothing is marked to reject.")]
    NothingToReject,
    #[error("Every group with rejects has no photo marked to keep. Keep at least one photo in a group.")]
    NoKeeper,
    #[error("There is nothing to undo in this batch.")]
    NothingToUndo,
    #[error("Only the last batch of a library can be undone. Undo the newer one first.")]
    NotLast,
    #[error(
        "This batch cannot be forgotten, because BurstHunter cannot tell that there is nothing left to undo. If the \
         library is on an external drive, connect it. Then try Undo."
    )]
    NotLost,
}

/// The rejects waiting in a library, from one read of the rows, so that the count, the size and the fingerprint
/// speak of the same photos. The fingerprint changes if any of them, its group or its content does.
pub struct PendingRejects {
    pub count: u64,
    pub bytes: u64,
    pub fingerprint: String,
}

impl PendingRejects {
    pub async fn of(library_id: i64) -> laravel::Result<Self> {
        let rejected =
            Photo::library_id.eq(library_id) & Photo::moved_batch_id.is_null() & Photo::decision.eq(Decision::Reject);
        let rows: Vec<(i64, Option<i64>, i64, String)> = db::table("photos")
            .filter(rejected)
            .select(["id", "group_id", "size_bytes", "content_hash"])
            .order_by("id")
            .get()
            .await?;
        let mut digest = Sha256::new();
        let mut bytes = 0;
        for (id, group_id, size, content_hash) in &rows {
            digest.update(format!("{id} {} {content_hash}\n", group_id.unwrap_or_default()));
            bytes += u64::try_from(*size)?;
        }
        Ok(Self {
            count: rows.len() as u64,
            bytes,
            fingerprint: digest.finalize().iter().map(|byte| format!("{byte:02x}")).collect(),
        })
    }
}

/// What apply takes: the unmoved photos of the groups that still offer a choice.
struct Selection {
    groups: Vec<Pick>,
    /// Groups with every photo rejected. Nothing of theirs is taken: one photo of a group always stays.
    skipped: u64,
}

struct Pick {
    /// Never empty.
    kept: Vec<Photo>,
    rejects: Vec<Photo>,
}

impl Selection {
    fn rejects(&self) -> impl Iterator<Item = &Photo> {
        self.groups.iter().flat_map(|group| &group.rejects)
    }
}

/// The result of an apply, to be saved.
#[derive(Default)]
struct Applied {
    /// Ids of the photos moved or added to the review album.
    moved: Vec<i64>,
    bytes: u64,
    failed: u64,
    skipped: u64,
    problems: Vec<Problem>,
    trouble: Option<(BatchError, String)>,
}

/// Queues an apply of the library's rejects, under a new batch. `confirmed` is the fingerprint of the
/// [`PendingRejects`] the user was shown: if they have changed since, nothing is queued.
pub async fn start_apply(library: &mut Library, confirmed: &str) -> laravel::Result<Result<Batch, Refusal>> {
    let Some(lock) = LibraryLock::try_acquire(library.id)? else {
        return Ok(Err(Refusal::Busy));
    };
    let id = library.id;
    // No decision can be saved between the comparison and the claim, and none after the claim.
    let opened = db::transaction_with_attempts(SAVE_ATTEMPTS, async |_tx| {
        take_write_lock().await?;
        open_batch(id, confirmed).await
    })
    .await?;
    // The job takes the lock itself, at once on the `sync` connection.
    drop(lock);
    library.refresh().await?;
    let batch = match opened {
        Ok(batch) => batch,
        Err(refusal) => return Ok(Err(refusal)),
    };
    let job = ApplyBatch { batch: batch.clone() };
    if let Err(error) = job.dispatch().await {
        give_up_apply(batch.id).await?;
        return Err(error);
    }
    library.refresh().await?;
    Ok(Ok(batch))
}

/// Call inside a transaction that holds the write lock.
async fn open_batch(library_id: i64, confirmed: &str) -> laravel::Result<Result<Batch, Refusal>> {
    let mut library = Library::find_or_fail(library_id).await?;
    if library.status.is_busy() {
        return Ok(Err(Refusal::Busy));
    }
    if library.status != LibraryStatus::Ready {
        return Ok(Err(Refusal::NotReady));
    }
    if PendingRejects::of(library_id).await?.fingerprint != confirmed {
        return Ok(Err(Refusal::Changed));
    }
    let selection = select(&library).await?;
    if selection.rejects().next().is_none() {
        return Ok(Err(if selection.skipped == 0 {
            Refusal::NothingToReject
        } else {
            Refusal::NoKeeper
        }));
    }
    let ready = Library::status.eq(LibraryStatus::Ready);
    if !claim(&mut library, LibraryStatus::Applying, ready).await? {
        return Ok(Err(Refusal::Busy));
    }
    Ok(Ok(create!(Batch {
        library: &library,
        rejects_fingerprint: confirmed.to_owned(),
    })
    .await?))
}

/// Queues the undo of a batch, which must be the last one of its library that has something to take back.
pub async fn start_undo(batch: &Batch) -> laravel::Result<Result<(), Refusal>> {
    let mut library = Library::find_or_fail(batch.library_id).await?;
    let Some(lock) = LibraryLock::try_acquire(library.id)? else {
        return Ok(Err(Refusal::Busy));
    };
    let batch = Batch::find_or_fail(batch.id).await?;
    if !batch.is_undoable() {
        return Ok(Err(Refusal::NothingToUndo));
    }
    if undoable(&library).await?.is_none_or(|last| last.id != batch.id) {
        return Ok(Err(Refusal::NotLast));
    }
    if !claim(&mut library, LibraryStatus::Undoing, scanning::claimable().await?).await? {
        return Ok(Err(Refusal::Busy));
    }
    drop(lock);
    let id = batch.id;
    if let Err(error) = (UndoBatch { batch }).dispatch().await {
        give_up_undo(id).await?;
        return Err(error);
    }
    Ok(Ok(()))
}

/// Forgets the batch that undo would take back, once what undo needs [is gone](is_lost). Only ever because the user
/// asked. Rows change, never a file or an album: the batch goes, its photos are no longer marked, and a scan is
/// queued to see what is there now.
pub async fn forget(batch: &Batch) -> laravel::Result<Result<(), Refusal>> {
    let mut library = Library::find_or_fail(batch.library_id).await?;
    let Some(lock) = LibraryLock::try_acquire(library.id)? else {
        return Ok(Err(Refusal::Busy));
    };
    library.refresh().await?;
    if library.status.is_busy() {
        return Ok(Err(Refusal::Busy));
    }
    let batch = Batch::find_or_fail(batch.id).await?;
    if !batch.is_undoable() {
        return Ok(Err(Refusal::NothingToUndo));
    }
    if undoable(&library).await?.is_none_or(|last| last.id != batch.id) {
        return Ok(Err(Refusal::NotLast));
    }
    if !is_lost(&library, &batch).await? {
        return Ok(Err(Refusal::NotLost));
    }
    db::transaction_with_attempts(SAVE_ATTEMPTS, async |_tx| {
        take_write_lock().await?;
        let moved = batch.photos().get().await?;
        unmark(&moved.iter().map(|photo| photo.id).collect::<Vec<_>>()).await?;
        batch.clone().delete().await?;
        // Or the result of an older batch would now read as what just happened.
        update!(Batch::query().filter(Batch::library_id.eq(batch.library_id)) { dismissed: true }).await?;
        Ok(())
    })
    .await?;
    drop(lock);
    scanning::start_scan(&mut library).await?;
    Ok(Ok(()))
}

/// Whether the batch cannot be undone any more. Folders: the library is there, but the batch's manifest is not.
/// Apple Photos: the library is there, but the last undo did not find the albums. `false` whenever that cannot be
/// told, as with a drive that is not connected. Only looks.
pub async fn is_lost(library: &Library, batch: &Batch) -> laravel::Result<bool> {
    if !batch.is_undoable() {
        return Ok(false);
    }
    let root = PathBuf::from(&library.path);
    match library.kind {
        LibraryKind::ApplePhotos => {
            if batch.error_kind != Some(BatchError::AlbumsGone) {
                return Ok(false);
            }
            Ok(
                task::spawn_blocking(move || is_in_place(&root) && libraries::check_photos_library(&root).is_ok())
                    .await?,
            )
        }
        LibraryKind::Folder => {
            let Some(manifest) = batch.manifest_path.clone() else {
                return Ok(false);
            };
            let folder = root.clone();
            let gone = task::spawn_blocking(move || {
                is_in_place(&folder) && apply::manifest_gone(&folder, Path::new(&manifest)).unwrap_or(false)
            });
            if !gone.await? {
                return Ok(false);
            }
            let known: Vec<String> = library
                .photos()
                .filter(Photo::moved_batch_id.is_null())
                .pluck(Photo::rel_path)
                .await?;
            Ok(task::spawn_blocking(move || holds_the_library(&root, &known)).await?)
        }
    }
}

/// Blocks. Whether the library's path still leads where it did when it was added.
fn is_in_place(root: &Path) -> bool {
    fs::canonicalize(root).is_ok_and(|real| real == root)
}

/// Blocks. Whether the folder shows that it is the library, and not what is left at its path while the drive is
/// away: one of the photos that were not moved is there. With no such photo on record, anything visible will do.
fn holds_the_library(root: &Path, known: &[String]) -> bool {
    if known.is_empty() {
        return fs::read_dir(root).is_ok_and(|mut entries| {
            entries.any(|entry| entry.is_ok_and(|entry| !entry.file_name().as_encoded_bytes().starts_with(b".")))
        });
    }
    known
        .iter()
        .any(|path| serve::photo(LibraryLayout::Folder, root, Path::new(path)).is_ok())
}

/// The batch that undo would take back (PRD F10).
pub async fn undoable(library: &Library) -> laravel::Result<Option<Batch>> {
    let batches = library
        .batches()
        .filter(Batch::status.ne(BatchStatus::Undone))
        .order_by(Batch::id.desc())
        .get()
        .await?;
    Ok(batches.into_iter().find(Batch::is_undoable))
}

/// The work of [`ApplyBatch`].
pub async fn apply(mut batch: Batch, lock: LibraryLock, photos: &PhotosAutomation) -> laravel::Result<()> {
    batch.refresh().await?;
    if batch.status != BatchStatus::Applying {
        return Ok(());
    }
    let mut library = Library::find_or_fail(batch.library_id).await?;
    let started = batch.manifest_path.is_some() || !batch.albums.0.is_empty();
    // Cut short before, or the library has been taken over since this was queued.
    if started || library.status != LibraryStatus::Applying {
        recover_batch(&library, &mut batch).await?;
        return release(library.id, LibraryStatus::Applying).await;
    }
    recover(&library, Some(batch.id)).await?;
    let Some(selection) = confirmed_selection(&library, &batch).await? else {
        cancel_changed(&mut batch).await?;
        return release(library.id, LibraryStatus::Applying).await;
    };
    let total = selection.rejects().count() as u64;
    update!(library { progress_total: total }).await?;
    match library.kind {
        LibraryKind::Folder => move_rejects(&library, batch, selection, lock).await,
        LibraryKind::ApplePhotos => fill_albums(&library, batch, selection, lock, photos.runner()).await,
    }
}

/// What `batch` is to take, or `None` if the rejects are no longer the ones that were confirmed. Decisions are
/// closed while the apply waits, but the job does not rely on that alone.
async fn confirmed_selection(library: &Library, batch: &Batch) -> laravel::Result<Option<Selection>> {
    db::transaction_with_attempts(SAVE_ATTEMPTS, async |_tx| {
        take_write_lock().await?;
        let found = PendingRejects::of(library.id).await?.fingerprint;
        if batch.rejects_fingerprint.as_ref() != Some(&found) {
            return Ok(None);
        }
        select(library).await.map(Some)
    })
    .await
}

async fn cancel_changed(batch: &mut Batch) -> laravel::Result<()> {
    let message = "Your rejects changed before apply could start, so nothing was moved. Check them, then apply again.";
    update!(batch {
        status: BatchStatus::Partial,
        error: message.to_owned(),
        error_kind: BatchError::Cancelled,
    })
    .await?;
    Ok(())
}

/// The work of [`UndoBatch`]. Safe to repeat.
pub async fn undo(mut batch: Batch, lock: LibraryLock, photos: &PhotosAutomation) -> laravel::Result<()> {
    let library = Library::find_or_fail(batch.library_id).await?;
    recover(&library, None).await?;
    batch.refresh().await?;
    if library.status != LibraryStatus::Undoing {
        return Ok(());
    }
    if undoable(&library).await?.is_none_or(|last| last.id != batch.id) {
        return release(library.id, LibraryStatus::Undoing).await;
    }
    match library.kind {
        LibraryKind::Folder => restore(&library, batch, lock).await,
        LibraryKind::ApplePhotos => remove_albums(&library, batch, lock, photos.runner()).await,
    }
}

/// Puts right the records of batches that were cut short. Call only while holding the library's lock. `false` if
/// one could not be looked at, because the library cannot be reached; it stays as it is.
pub async fn recover(library: &Library, except: Option<i64>) -> laravel::Result<bool> {
    let cut_short = library
        .batches()
        .filter(Batch::status.eq(BatchStatus::Applying))
        .order_by(Batch::id)
        .get()
        .await?;
    let mut all = true;
    for mut batch in cut_short {
        if Some(batch.id) != except {
            all &= recover_batch(library, &mut batch).await?;
        }
    }
    Ok(all)
}

/// For an apply job that failed for good, or could not be queued.
pub async fn give_up_apply(batch_id: i64) -> laravel::Result<()> {
    let Some(mut batch) = Batch::find(batch_id).await? else {
        return Ok(());
    };
    let Some(_lock) = LibraryLock::try_acquire(batch.library_id)? else {
        return Ok(());
    };
    batch.refresh().await?;
    if batch.status != BatchStatus::Applying {
        return Ok(());
    }
    let library = Library::find_or_fail(batch.library_id).await?;
    recover_batch(&library, &mut batch).await?;
    release(library.id, LibraryStatus::Applying).await
}

/// For an undo job that failed for good, or could not be queued.
pub async fn give_up_undo(batch_id: i64) -> laravel::Result<()> {
    let Some(mut batch) = Batch::find(batch_id).await? else {
        return Ok(());
    };
    let Some(_lock) = LibraryLock::try_acquire(batch.library_id)? else {
        return Ok(());
    };
    batch.refresh().await?;
    let library = Library::find_or_fail(batch.library_id).await?;
    if library.status != LibraryStatus::Undoing || batch.status == BatchStatus::Undone {
        return Ok(());
    }
    let message = "Undo stopped unexpectedly. Undo again; the BurstHunter log has the details.";
    note(&mut batch, BatchError::Failed, message.to_owned(), Vec::new()).await?;
    release(library.id, LibraryStatus::Undoing).await
}

async fn select(library: &Library) -> laravel::Result<Selection> {
    let photos = library
        .photos()
        .filter(Photo::group_id.is_not_null() & Photo::moved_batch_id.is_null())
        .order_by(Photo::captured_at_ms)
        .order_by(Photo::rel_path)
        .order_by(Photo::id)
        .get()
        .await?;
    let mut groups: BTreeMap<i64, Vec<Photo>> = BTreeMap::new();
    for photo in photos {
        if let Some(group_id) = photo.group_id {
            groups.entry(group_id).or_default().push(photo);
        }
    }
    let mut selection = Selection {
        groups: Vec::new(),
        skipped: 0,
    };
    for members in groups.into_values().filter(|members| members.len() >= 2) {
        let (rejects, kept): (Vec<Photo>, Vec<Photo>) = members
            .into_iter()
            .partition(|photo| photo.decision == Decision::Reject);
        if kept.is_empty() {
            selection.skipped += 1;
        } else {
            selection.groups.push(Pick { kept, rejects });
        }
    }
    Ok(selection)
}

/// Apply for a folder library.
async fn move_rejects(
    library: &Library,
    mut batch: Batch,
    selection: Selection,
    lock: LibraryLock,
) -> laravel::Result<()> {
    let mut ids = HashMap::new();
    let mut groups = Vec::new();
    for pick in &selection.groups {
        if pick.rejects.is_empty() {
            continue;
        }
        for photo in &pick.rejects {
            ids.insert(PathBuf::from(&photo.rel_path), photo.id);
        }
        let kept = pick.kept.iter().map(as_scanned).collect::<laravel::Result<Vec<_>>>()?;
        let rejects = pick
            .rejects
            .iter()
            .map(as_scanned)
            .collect::<laravel::Result<Vec<_>>>()?;
        groups.push((kept, rejects));
    }
    let total = ids.len() as u64;

    let root = PathBuf::from(&library.path);
    let (records, mut requests) = mpsc::channel::<(PathBuf, oneshot::Sender<bool>)>(1);
    let work = task::spawn_blocking(move || {
        let result = apply_to_folder(&root, groups, |manifest| ask(&records, manifest.to_path_buf()));
        (result, lock)
    });
    // The engine waits for each answer, and moves nothing unless the manifest has been saved.
    while let Some((manifest, reply)) = requests.recv().await {
        let saved = match manifest.to_str() {
            Some(path) => update!(batch {
                manifest_path: path.to_owned()
            })
            .await
            .map(drop),
            None => Err(laravel::Error::msg("the manifest's path is not UTF-8")),
        };
        answer(reply, saved);
    }
    let ((result, left_alone), _lock) = work.await?;

    let mut applied = Applied {
        skipped: selection.skipped + left_alone.len() as u64,
        ..Applied::default()
    };
    for path in left_alone.into_iter().flatten() {
        applied.failed += 1;
        let reason = "Its group was left alone: no photo to keep is there as it was scanned.";
        applied.problems.push(problem(&path, reason));
    }
    match result {
        Ok(report) => {
            let ApplyReport {
                moved,
                bytes_moved,
                failed,
                ..
            } = report;
            applied.moved = moved.iter().filter_map(|path| ids.get(path).copied()).collect();
            applied.bytes = bytes_moved;
            applied.failed += failed.len() as u64;
            let failed = failed
                .iter()
                .map(|failure| problem(&failure.rel_path, failure.error.to_string()));
            applied.problems.extend(failed);
            if applied.failed > 0 {
                let message = match applied.failed {
                    1 => "1 photo could not be moved and stayed where it was.".to_owned(),
                    failed => format!("{failed} photos could not be moved and stayed where they were."),
                };
                applied.trouble = Some((BatchError::FilesFailed, message));
            }
        }
        Err(error) => {
            // The engine gave up before the first move.
            update!(batch {
                manifest_path: None::<String>
            })
            .await?;
            applied.failed = total;
            let kind = match &error {
                ApplyError::Library { .. } => BatchError::LibraryNotFound,
                _ => BatchError::Failed,
            };
            applied.trouble = Some((kind, format!("Nothing was moved: {error}")));
        }
    }
    save_apply(library.id, &batch, applied).await
}

type Groups = Vec<(Vec<Reject>, Vec<Reject>)>;

/// Blocks. Moves the rejects of every group that still has a photo to keep, and returns the paths of the rejects
/// of the other groups.
fn apply_to_folder(
    root: &Path,
    groups: Groups,
    record: impl FnOnce(&Path) -> io::Result<()>,
) -> (Result<ApplyReport, ApplyError>, Vec<Vec<PathBuf>>) {
    let unusable = |source| ApplyError::Library {
        path: root.to_path_buf(),
        source,
    };
    match fs::canonicalize(root) {
        Ok(real) if real == root => {}
        Ok(_) => {
            let moved = io::Error::other("the folder has moved, or become a link");
            return (Err(unusable(moved)), Vec::new());
        }
        Err(error) => return (Err(unusable(error)), Vec::new()),
    }
    let mut rejects = Vec::new();
    let mut left_alone = Vec::new();
    for (kept, others) in groups {
        if kept.iter().any(|photo| is_there(root, photo)) {
            rejects.extend(others);
        } else {
            left_alone.push(others.into_iter().map(|photo| photo.rel_path).collect());
        }
    }
    (apply::apply_recorded(root, &rejects, record), left_alone)
}

/// Whether the photo's file is where it was scanned, with the same size and time.
fn is_there(root: &Path, photo: &Reject) -> bool {
    let Ok(opened) = serve::photo(LibraryLayout::Folder, root, &photo.rel_path) else {
        return false;
    };
    let Ok((size, Ok(mtime))) = opened.file.metadata().map(|file| (file.len(), file.modified())) else {
        return false;
    };
    let found = FileEntry {
        rel_path: photo.rel_path.clone(),
        size,
        mtime,
    };
    found.stamp() == photo.stamp
}

fn as_scanned(photo: &Photo) -> laravel::Result<Reject> {
    let analysis = photo.analysis()?;
    Ok(Reject {
        rel_path: PathBuf::from(&photo.rel_path),
        stamp: analysis.stamp,
        content_hash: analysis.content_hash,
    })
}

/// Apply for an Apple Photos library: albums only, no file is touched.
async fn fill_albums(
    library: &Library,
    mut batch: Batch,
    selection: Selection,
    lock: LibraryLock,
    runner: Runner,
) -> laravel::Result<()> {
    let mut applied = Applied {
        skipped: selection.skipped,
        ..Applied::default()
    };
    let mut picks = Vec::new();
    // The rejects of each pick, in its order.
    let mut wanted = Vec::new();
    for group in &selection.groups {
        let mut pick = AlbumPick {
            keepers: group.kept.iter().filter_map(asset_id).collect(),
            rejects: Vec::new(),
        };
        let mut photos = Vec::new();
        for photo in &group.rejects {
            match asset_id(photo) {
                Some(id) => {
                    pick.rejects.push(id.clone());
                    photos.push((id, photo));
                }
                None => {
                    applied.failed += 1;
                    let reason = "It has no Photos id.";
                    applied.problems.push(problem(Path::new(&photo.rel_path), reason));
                }
            }
        }
        picks.push(pick);
        wanted.push(photos);
    }
    let date = local_date(laravel::now().timestamp().as_second())
        .ok_or_else(|| laravel::Error::msg("today's date is out of range"))?;

    let (records, mut requests) = mpsc::channel::<(CreatedAlbum, oneshot::Sender<bool>)>(1);
    let work = task::spawn_blocking(move || {
        let result = photos_albums::apply(&*runner, date, &picks, |album| ask(&records, album.clone()));
        let (report, failure) = match result {
            Ok(report) => (report, None),
            Err(error) => (error.report, Some(error.failure)),
        };
        // Most likely made in the wrong library: take the empty albums away while it is still open.
        let removed = if report.nothing_found() {
            photos_albums::remove_empty(&*runner, &report).deleted
        } else {
            Vec::new()
        };
        (report, failure, removed, lock)
    });
    while let Some((album, reply)) = requests.recv().await {
        answer(reply, batch.record_album(album).await);
    }
    let (report, failure, removed, _lock) = work.await?;

    let mut albums = batch.albums.0.clone();
    for result in &report.albums {
        if !albums.iter().any(|album| album.id == result.album.id) {
            albums.push(result.album.clone());
        }
    }
    albums.retain(|album| !removed.iter().any(|gone| gone.id == album.id));
    let left = albums.len();
    update!(batch {
        albums: db::Json(albums)
    })
    .await?;

    let mut rejects = Vec::new();
    for (index, photos) in wanted.into_iter().enumerate() {
        if !report.left_alone.contains(&index) {
            rejects.extend(photos);
            continue;
        }
        applied.skipped += 1;
        applied.failed += photos.len() as u64;
        for (_, photo) in photos {
            let reason = "Its group was left alone: Photos does not know any photo to keep in it.";
            applied.problems.push(problem(Path::new(&photo.rel_path), reason));
        }
    }
    let mut unknown = HashSet::new();
    if let Some(review) = report
        .albums
        .iter()
        .find(|result| result.album.kind == AlbumKind::Review)
    {
        unknown.extend(&review.not_found);
        // Scripts run in order and stop at the first failure, so these are the photos that were dealt with.
        let dealt_with = review.added + review.not_found.len();
        for (id, photo) in rejects.iter().take(dealt_with) {
            if unknown.contains(id) {
                let reason = "Photos does not know this photo.";
                applied.problems.push(problem(Path::new(&photo.rel_path), reason));
            } else {
                applied.moved.push(photo.id);
                applied.bytes += photo.size_bytes;
            }
        }
    }
    applied.failed += (rejects.len() - applied.moved.len()) as u64;
    let left_alone = report.left_alone.len();
    let missing = report.albums.iter().any(|result| !result.not_found.is_empty());
    applied.trouble = if let Some(failure) = failure {
        Some(apply_failure(&failure))
    } else if report.nothing_found() {
        let mut message = "Photos did not know any of the photos to keep, so nothing was put up for review. It \
                           probably has another library open: open this one in Photos, then apply again. If you \
                           deleted them, scan again first."
            .to_owned();
        if left > 0 {
            message.push_str(" Undo removes the empty albums.");
        }
        Some((BatchError::NothingFound, message))
    } else if missing {
        let mut message = "Photos did not know some of these photos: they were deleted since the scan, or another \
                           library is open."
            .to_owned();
        if left_alone > 0 {
            message.push_str(&format!(
                " Groups left alone, because it knows none of the photos to keep in them: {left_alone}."
            ));
        }
        Some((BatchError::PartlyFound, message))
    } else if applied.failed > 0 {
        let message = match applied.failed {
            1 => "1 photo could not be added to the album.".to_owned(),
            failed => format!("{failed} photos could not be added to the album."),
        };
        Some((BatchError::FilesFailed, message))
    } else {
        None
    };
    save_apply(library.id, &batch, applied).await
}

fn asset_id(photo: &Photo) -> Option<AssetId> {
    photo.asset_uuid.as_deref()?.parse().ok()
}

fn apply_failure(failure: &ApplyFailure) -> (BatchError, String) {
    match failure {
        ApplyFailure::Script(ScriptError::NotResponding) => (
            BatchError::NotResponding,
            "Photos did not respond in time. Make sure it is open and idle, then try again. An empty BurstHunter \
             album may be left in Photos."
                .to_owned(),
        ),
        ApplyFailure::Script(error) => script_failure(error),
        ApplyFailure::NotRecorded { .. } => (BatchError::Failed, "A new album could not be recorded.".to_owned()),
    }
}

fn script_failure(error: &ScriptError) -> (BatchError, String) {
    match error {
        ScriptError::NotAuthorized => (
            BatchError::NotAuthorized,
            "BurstHunter is not allowed to control Photos. In System Settings → Privacy & Security → Automation, \
             allow the terminal or app running BurstHunter to control Photos, then try again."
                .to_owned(),
        ),
        ScriptError::NotResponding => (
            BatchError::NotResponding,
            "Photos did not respond in time. Make sure it is open and idle, then try again.".to_owned(),
        ),
        other => (BatchError::Failed, format!("Photos could not do this: {other}.")),
    }
}

async fn save_apply(library_id: i64, batch: &Batch, applied: Applied) -> laravel::Result<()> {
    let Applied {
        moved,
        bytes,
        failed,
        skipped,
        mut problems,
        trouble,
    } = applied;
    problems.truncate(PROBLEMS_KEPT);
    let status = if trouble.is_some() {
        BatchStatus::Partial
    } else {
        BatchStatus::Applied
    };
    let (error_kind, error) = trouble.unzip();
    db::transaction_with_attempts(SAVE_ATTEMPTS, async |_tx| {
        take_write_lock().await?;
        mark_moved(batch.id, &moved).await?;
        let mut batch = batch.clone();
        update!(batch {
            status: status,
            files_moved: moved.len() as u64,
            bytes_moved: bytes,
            files_failed: failed,
            groups_skipped: skipped,
            error: error.clone(),
            error_kind: error_kind,
            problems: db::Json(problems.clone()),
        })
        .await?;
        update!(Library::query().filter(Library::id.eq(library_id)) {
            progress_done: moved.len() as u64
        })
        .await?;
        release(library_id, LibraryStatus::Applying).await
    })
    .await
}

async fn mark_moved(batch_id: i64, ids: &[i64]) -> laravel::Result<()> {
    for chunk in ids.chunks(ROWS) {
        update!(Photo::query().filter(Photo::id.is_in(chunk)) {
            moved_batch_id: batch_id
        })
        .await?;
    }
    Ok(())
}

async fn recover_batch(library: &Library, batch: &mut Batch) -> laravel::Result<bool> {
    let mut moved = Vec::new();
    let mut bytes = 0;
    let (kind, message) = if let Some(manifest) = batch.manifest_path.clone() {
        let root = PathBuf::from(&library.path);
        match task::spawn_blocking(move || apply::moved(&root, Path::new(&manifest))).await? {
            Ok(left) => {
                let ids: HashMap<String, i64> = library
                    .photos()
                    .filter(Photo::moved_batch_id.is_null())
                    .get()
                    .await?
                    .into_iter()
                    .map(|photo| (photo.rel_path, photo.id))
                    .collect();
                for photo in left {
                    if let Some(id) = photo.rel_path.to_str().and_then(|path| ids.get(path)) {
                        moved.push(*id);
                        bytes += photo.size;
                    }
                }
                let message = match moved.len() {
                    1 => "Apply was interrupted after moving 1 photo. Undo puts it back.".to_owned(),
                    left => format!("Apply was interrupted after moving {left} photos. Undo puts them back."),
                };
                (BatchError::Interrupted, message)
            }
            Err(error @ (UndoError::Library { .. } | UndoError::Forbidden { .. })) => {
                let message = format!("Apply was interrupted, and the library cannot be looked at: {error}");
                note(batch, BatchError::LibraryNotFound, message, Vec::new()).await?;
                return Ok(false);
            }
            Err(error) => (BatchError::Interrupted, format!("Apply was interrupted, and {error}")),
        }
    } else if !batch.albums.0.is_empty() {
        let message = "Apply was interrupted. Undo removes the albums it made; then apply again.";
        (BatchError::Interrupted, message.to_owned())
    } else {
        let message = "Apply was cancelled before anything was moved. Apply again.";
        (BatchError::Cancelled, message.to_owned())
    };
    db::transaction_with_attempts(SAVE_ATTEMPTS, async |_tx| {
        take_write_lock().await?;
        mark_moved(batch.id, &moved).await?;
        let mut saved = batch.clone();
        update!(saved {
            status: BatchStatus::Partial,
            files_moved: moved.len() as u64,
            bytes_moved: bytes,
            error: message.clone(),
            error_kind: kind,
        })
        .await?;
        Ok(())
    })
    .await?;
    batch.refresh().await?;
    Ok(true)
}

/// Undo for a folder library.
async fn restore(library: &Library, mut batch: Batch, lock: LibraryLock) -> laravel::Result<()> {
    let Some(manifest) = batch.manifest_path.clone() else {
        return release(library.id, LibraryStatus::Undoing).await;
    };
    let root = PathBuf::from(&library.path);
    let work = task::spawn_blocking(move || (apply::undo(&root, Path::new(&manifest)), lock));
    let (result, _lock) = work.await?;
    let (kind, message, problems) = match result {
        Ok(report) => return save_restore(library, &batch, report).await,
        Err(UndoError::Conflicts(conflicts)) => {
            let message = match conflicts.len() {
                1 => "Nothing was restored: 1 file is in the way. Move it aside, then undo again.".to_owned(),
                files => {
                    format!("Nothing was restored: {files} files are in the way. Move them aside, then undo again.")
                }
            };
            let problems = conflicts
                .iter()
                .map(|failure| problem(&failure.rel_path, failure.error.to_string()))
                .collect();
            (BatchError::Conflicts, message, problems)
        }
        Err(error @ UndoError::Library { .. }) => {
            let message = format!("Nothing was restored: {error}. If it is on an external drive, connect it.");
            (BatchError::LibraryNotFound, message, Vec::new())
        }
        Err(error) => (BatchError::Failed, format!("Nothing was restored: {error}"), Vec::new()),
    };
    note(&mut batch, kind, message, problems).await?;
    release(library.id, LibraryStatus::Undoing).await
}

async fn save_restore(library: &Library, batch: &Batch, report: UndoReport) -> laravel::Result<()> {
    let back: HashSet<&Path> = report
        .restored
        .iter()
        .chain(&report.in_place)
        .map(PathBuf::as_path)
        .collect();
    let missing: HashSet<&Path> = report.missing.iter().map(PathBuf::as_path).collect();
    let failed = report.failed.len() as u64;
    let problems: Vec<Problem> = report
        .failed
        .iter()
        .map(|failure| problem(&failure.rel_path, failure.error.to_string()))
        .collect();
    db::transaction_with_attempts(SAVE_ATTEMPTS, async |_tx| {
        take_write_lock().await?;
        let mut returned = Vec::new();
        for photo in batch.photos().get().await? {
            let path = Path::new(&photo.rel_path);
            if missing.contains(path) {
                // Deleted from the review folder by someone else: there is no photo to describe any more.
                photo.delete().await?;
            } else if failed == 0 || back.contains(path) {
                returned.push(photo.id);
            }
        }
        unmark(&returned).await?;
        let mut saved = batch.clone();
        if failed == 0 {
            mark_undone(&mut saved, None).await?;
        } else {
            let message = match failed {
                1 => "1 photo could not be moved back. Undo again to retry.".to_owned(),
                _ => format!("{failed} photos could not be moved back. Undo again to retry."),
            };
            note(&mut saved, BatchError::FilesFailed, message, problems.clone()).await?;
            update!(saved {
                status: BatchStatus::Partial
            })
            .await?;
        }
        grouping::regroup(library).await?;
        release(library.id, LibraryStatus::Undoing).await
    })
    .await
}

/// Undo for an Apple Photos library: removes albums, never photos. An album that is not found, or could not be
/// removed, stays on the batch so that undo can be tried again.
async fn remove_albums(library: &Library, mut batch: Batch, lock: LibraryLock, runner: Runner) -> laravel::Result<()> {
    let mut lock = lock;
    let mut trouble = None;
    let mut renamed = false;
    for album in batch.albums.0.clone() {
        let runner = Runner::clone(&runner);
        let one = album.clone();
        let work = task::spawn_blocking(move || (photos_albums::undo(&*runner, &[one]), lock));
        let (report, held) = work.await?;
        lock = held;
        if let Some((_, error)) = report.failed.first() {
            trouble = Some(script_failure(error));
        } else if !report.gone.is_empty() {
            let message = "An album was not found. Photos may have another library open: open this one, then undo \
                           again.";
            trouble.get_or_insert((BatchError::AlbumsGone, message.to_owned()));
        } else {
            renamed |= !report.renamed.is_empty();
            // Saved one by one: an album removed twice would count as not found.
            let mut albums = batch.albums.clone();
            albums.0.retain(|kept| kept.id != album.id);
            update!(batch { albums }).await?;
        }
    }
    let Some((kind, message)) = trouble else {
        let notice = renamed.then(|| "An album you renamed was left in Photos.".to_owned());
        return db::transaction_with_attempts(SAVE_ATTEMPTS, async |_tx| {
            take_write_lock().await?;
            let moved = batch.photos().get().await?;
            unmark(&moved.iter().map(|photo| photo.id).collect::<Vec<_>>()).await?;
            mark_undone(&mut batch.clone(), notice.clone()).await?;
            grouping::regroup(library).await?;
            release(library.id, LibraryStatus::Undoing).await
        })
        .await;
    };
    note(&mut batch, kind, message, Vec::new()).await?;
    update!(batch {
        status: BatchStatus::Partial
    })
    .await?;
    release(library.id, LibraryStatus::Undoing).await
}

async fn unmark(ids: &[i64]) -> laravel::Result<()> {
    for chunk in ids.chunks(ROWS) {
        update!(Photo::query().filter(Photo::id.is_in(chunk)) {
            moved_batch_id: None::<i64>
        })
        .await?;
    }
    Ok(())
}

async fn mark_undone(batch: &mut Batch, notice: Option<String>) -> laravel::Result<()> {
    update!(batch {
        status: BatchStatus::Undone,
        undone_at: laravel::now().timestamp(),
        files_failed: 0_u64,
        dismissed: false,
        error: notice,
        error_kind: None::<BatchError>,
        problems: db::Json(Vec::<Problem>::new()),
    })
    .await?;
    Ok(())
}

/// Records why an undo did not finish. The batch's status stays.
async fn note(batch: &mut Batch, kind: BatchError, message: String, problems: Vec<Problem>) -> laravel::Result<()> {
    let mut problems = problems;
    let failed = problems.len() as u64;
    problems.truncate(PROBLEMS_KEPT);
    update!(batch {
        files_failed: failed,
        dismissed: false,
        error: message,
        error_kind: kind,
        problems: db::Json(problems),
    })
    .await?;
    Ok(())
}

async fn claim(library: &mut Library, status: LibraryStatus, from: Condition) -> laravel::Result<bool> {
    let claimed = update!(Library::query().filter(Library::id.eq(library.id) & from) {
        status: status,
        progress_done: 0_u64,
        progress_total: 0_u64,
    })
    .await?;
    library.refresh().await?;
    Ok(claimed == 1)
}

/// Ends the claim of an apply or undo, unless the library has been taken over meanwhile. What the last scan had
/// to say about the library stays.
async fn release(library_id: i64, claimed: LibraryStatus) -> laravel::Result<()> {
    let library = Library::find_or_fail(library_id).await?;
    let status = if library.error.is_some() {
        LibraryStatus::Error
    } else {
        LibraryStatus::Ready
    };
    update!(Library::query().filter(Library::id.eq(library_id) & Library::status.eq(claimed)) { status: status })
        .await?;
    Ok(())
}

/// For the engine's blocking threads: hands `value` to the async side to be saved, and waits to hear that it was.
fn ask<T>(records: &mpsc::Sender<(T, oneshot::Sender<bool>)>, value: T) -> io::Result<()> {
    let refused = || io::Error::other("the database could not record it");
    let (reply, saved) = oneshot::channel();
    records.blocking_send((value, reply)).map_err(|_| refused())?;
    if saved.blocking_recv().map_err(|_| refused())? {
        Ok(())
    } else {
        Err(refused())
    }
}

fn answer(reply: oneshot::Sender<bool>, saved: laravel::Result<()>) {
    if let Err(error) = &saved {
        tracing::error!(%error, "could not record a batch");
    }
    // Nobody waits if the engine's thread is gone; then there is nothing to tell.
    let _ = reply.send(saved.is_ok());
}

fn problem(path: &Path, reason: impl Into<String>) -> Problem {
    Problem {
        path: path.to_string_lossy().into_owned(),
        reason: reason.into(),
    }
}
