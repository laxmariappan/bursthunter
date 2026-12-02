//! Moves rejected photos of a folder library into its review folder, and back (PRD F9, F10).
//!
//! This is the only part of the engine that touches the user's photos, and it only ever **moves** them:
//!
//! - nothing is ever overwritten: every move fails if the destination exists, atomically;
//! - the bytes and mtime of a photo are never changed;
//! - paths are followed one folder at a time without following symlinks, so no move can leave the library;
//! - `manifest.json` is complete and on disk before the first photo moves. It is the plan; what actually
//!   happened is read from the file system, so a batch cut short at any point can be undone;
//! - nothing inside a `*.photoslibrary` package is ever touched.
//!
//! A move is a rename. Where the file system cannot make a rename refuse an existing destination, a hard link is
//! tried, and without those (exFAT) an empty file claims the name and the photo is renamed over it. Across
//! devices (another volume mounted inside the library) the photo is copied under a temporary hidden name,
//! synced, read back and compared, given its real name, and only then removed from its old place. No final name
//! ever shows part of a photo. Such a copy keeps bytes, permissions, mtime and (on macOS) creation date, but not
//! extended attributes such as Finder tags.

mod fsops;
mod manifest;

use std::collections::{HashMap, HashSet};
use std::ffi::OsString;
use std::fmt;
use std::fs;
use std::io;
use std::path::{Component, Path, PathBuf};

use rayon::prelude::*;
use rustix::io::Errno;

use crate::hash::ContentHash;
use crate::scan::{FileStamp, REVIEW_DIR, is_photos_library, photo_kind};
use fsops::{Dir, Entry, Primitives, Spot};
use manifest::{MANIFEST_FILE, Manifest, Record};

/// A photo to move away, as the scan and analysis saw it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Reject {
    /// Relative to the library root.
    pub rel_path: PathBuf,
    /// [`Analysis::stamp`](crate::analyze::Analysis::stamp): the file is only moved if it still has this size
    /// and mtime.
    pub stamp: FileStamp,
    /// [`Analysis::content_hash`](crate::analyze::Analysis::content_hash): and these bytes.
    pub content_hash: ContentHash,
}

/// Why one photo was not moved.
#[derive(Debug, thiserror::Error)]
pub enum FileError {
    #[error("refused path: {0}")]
    UnsafePath(&'static str),
    #[error("the file is not there")]
    Missing,
    #[error("not a regular file, or reached through a symlink")]
    NotRegular,
    #[error("the file has changed")]
    Changed,
    #[error("listed more than once")]
    Duplicate,
    #[error("something already exists at the destination")]
    Exists,
    #[error("{0}")]
    Io(#[from] io::Error),
}

impl From<Errno> for FileError {
    fn from(errno: Errno) -> Self {
        match errno {
            Errno::NOENT => Self::Missing,
            // What opening a symlink, or a file as a folder, without following it gives.
            Errno::LOOP | Errno::NOTDIR => Self::NotRegular,
            Errno::EXIST => Self::Exists,
            other => Self::Io(other.into()),
        }
    }
}

/// A photo, and why it was not moved.
#[derive(Debug)]
pub struct Failure {
    /// The photo's path in the library, relative to its root.
    pub rel_path: PathBuf,
    pub error: FileError,
}

impl fmt::Display for Failure {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}: {}", self.rel_path.display(), self.error)
    }
}

/// What [`apply`] did. Paths are relative to the library root, in the order the rejects were given.
#[derive(Debug)]
pub struct ApplyReport {
    /// The batch's manifest, needed by [`undo`]. `None` if no reject passed the checks; nothing was created
    /// then. A batch whose moves all failed afterwards still has one.
    pub manifest_path: Option<PathBuf>,
    pub moved: Vec<PathBuf>,
    /// Total size of the moved photos.
    pub bytes_moved: u64,
    /// Photos that stayed where they were.
    pub failed: Vec<Failure>,
}

/// Why [`apply`] gave up before moving anything.
#[derive(Debug, thiserror::Error)]
pub enum ApplyError {
    #[error("will not move photos in {path}: {reason}")]
    Forbidden { path: PathBuf, reason: &'static str },
    #[error("cannot open the library {path}: {source}")]
    Library { path: PathBuf, source: io::Error },
    #[error("cannot create a review folder in {path}: {source}")]
    Review { path: PathBuf, source: io::Error },
    #[error("cannot write {path}: {source}")]
    Manifest { path: PathBuf, source: io::Error },
    /// The caller of [`apply_recorded`] could not note the batch down.
    #[error("the batch {path} could not be recorded: {source}")]
    NotRecorded { path: PathBuf, source: io::Error },
}

/// What [`undo`] did. Paths are relative to the library root, in the order of the manifest.
#[derive(Debug, Default)]
pub struct UndoReport {
    /// Moved back.
    pub restored: Vec<PathBuf>,
    pub bytes_restored: u64,
    /// Nothing to do: the photo is at its original path (never moved, or already back). If an interrupted move
    /// left something in the review folder too, it stays there. Also listed here: another file at the original
    /// path while the review folder holds nothing.
    pub in_place: Vec<PathBuf>,
    /// Neither in the review folder nor at the original path: removed by someone else.
    pub missing: Vec<PathBuf>,
    /// Could not be moved back; running [`undo`] again retries them.
    pub failed: Vec<Failure>,
}

/// Why [`undo`] refused to move anything.
#[derive(Debug, thiserror::Error)]
pub enum UndoError {
    #[error("will not move photos in {path}: {reason}")]
    Forbidden { path: PathBuf, reason: &'static str },
    #[error("cannot open the library {path}: {source}")]
    Library { path: PathBuf, source: io::Error },
    #[error("cannot use the manifest {path}: {reason}")]
    Manifest { path: PathBuf, reason: String },
    /// Every photo that stands in the way.
    #[error("nothing was restored, because of {}", list(.0))]
    Conflicts(Vec<Failure>),
}

fn list(failures: &[Failure]) -> String {
    let each: Vec<String> = failures.iter().map(ToString::to_string).collect();
    format!("{} conflicts: {}", failures.len(), each.join("; "))
}

/// Moves `rejects` into `<library>/_bursthunter_review/<batch>/`, keeping their relative paths.
///
/// A photo that cannot be moved is reported in [`ApplyReport::failed`] and does not stop the others. Every
/// reject is read once to check its bytes. Blocks: call it off any async executor.
pub fn apply(library: &Path, rejects: &[Reject]) -> Result<ApplyReport, ApplyError> {
    apply_recorded(library, rejects, |_| Ok(()))
}

/// [`apply`], telling the caller about the batch before anything moves, so that [`undo`] stays possible even if
/// the process dies half way.
///
/// `record` is given the path of the manifest once it is on disk. If it fails, nothing is moved (the batch
/// folder with its manifest remains). It is not called if there is nothing to move.
pub fn apply_recorded(
    library: &Path,
    rejects: &[Reject],
    record: impl FnOnce(&Path) -> io::Result<()>,
) -> Result<ApplyReport, ApplyError> {
    apply_with(library, rejects, &Primitives::SYSTEM, record)
}

/// Moves the photos of a batch back to where they were.
///
/// First every photo of the manifest is checked; if anything stands in the way of any of them (something at the
/// original path, a changed file in the review folder, a symlink) nothing at all is moved and all of it is
/// listed in [`UndoError::Conflicts`]. The manifest is not trusted: it must be
/// `<library>/_bursthunter_review/<batch>/manifest.json` and may only name photos inside that batch and the
/// library. The manifest and the batch folders are left behind. Blocks, like [`apply`].
///
/// Also removes what interrupted moves of these photos left behind and is provably stale: partial copies, and
/// the notes of the exFAT way of moving once the photo they belong to is whole at its original path.
pub fn undo(library: &Path, manifest_path: &Path) -> Result<UndoReport, UndoError> {
    undo_with(library, manifest_path, &Primitives::SYSTEM)
}

/// A photo of a batch that is no longer at its place, but in the batch's folder.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Moved {
    /// Relative to the library root.
    pub rel_path: PathBuf,
    /// In bytes, as the manifest has it.
    pub size: u64,
}

/// Which photos of a batch have been moved, in the order of the manifest: what a caller needs to put its records
/// right after an [`apply`] that was cut short. Changes nothing. Takes the same care as [`undo`] with the
/// manifest, and likewise reads the photos to check them.
pub fn moved(library: &Path, manifest_path: &Path) -> Result<Vec<Moved>, UndoError> {
    let (real, root) = open_for_undo(library)?;
    let (manifest, batch) = manifest::open(&real, &root, manifest_path).map_err(|reason| UndoError::Manifest {
        path: manifest_path.to_path_buf(),
        reason,
    })?;
    let left: Vec<bool> = manifest
        .files
        .par_iter()
        .map(|record| match examine(&root, &batch, record) {
            Ok(Step::Restore(_)) => true,
            Ok(Step::InPlace | Step::Missing) => false,
            // Something is in the way of undoing it. It has left if the batch folder holds anything under its name.
            Err(_) => safe_parts(Path::new(&record.from))
                .and_then(|(folders, name)| Ok(fsops::look(&batch, &folders, &name)?.is_some()))
                .unwrap_or(false),
        })
        .collect();
    Ok(manifest
        .files
        .iter()
        .zip(left)
        .filter(|(_, left)| *left)
        .map(|(record, _)| Moved {
            rel_path: PathBuf::from(&record.from),
            size: record.size,
        })
        .collect())
}

/// Whether the manifest of a batch is gone for good: the library can be opened, `manifest_path` is where one of its
/// manifests belongs, and one of the names on the way there does not exist. `false` if the manifest is there, even
/// if it cannot be used. An error if it cannot be told: the library or a folder cannot be opened, or a link stands
/// in the way. Changes nothing.
pub fn manifest_gone(library: &Path, manifest_path: &Path) -> Result<bool, UndoError> {
    let (real, root) = open_for_undo(library)?;
    manifest::is_gone(&real, &root, manifest_path).map_err(|reason| UndoError::Manifest {
        path: manifest_path.to_path_buf(),
        reason,
    })
}

/// Why a library may not be operated on, or could not be opened.
enum Refusal {
    Forbidden(&'static str),
    Io(io::Error),
}

/// Resolves and opens the library root.
fn open_library(library: &Path) -> Result<(PathBuf, Dir), Refusal> {
    let real = fs::canonicalize(library).map_err(Refusal::Io)?;
    if real.iter().any(is_photos_library) {
        return Err(Refusal::Forbidden("it is part of a Photos library"));
    }
    if real.iter().any(|part| part.eq_ignore_ascii_case(REVIEW_DIR)) {
        return Err(Refusal::Forbidden("it is inside a review folder"));
    }
    let root = Dir::open(&real).map_err(|e| Refusal::Io(e.into()))?;
    Ok((real, root))
}

/// The folder names and file name of a path that may be moved, relative to a library root.
fn safe_parts(rel_path: &Path) -> Result<(Vec<OsString>, OsString), FileError> {
    let refuse = |reason| Err(FileError::UnsafePath(reason));
    let mut parts = Vec::new();
    for component in rel_path.components() {
        let Component::Normal(part) = component else {
            return refuse("it is not a plain relative path");
        };
        if part.as_encoded_bytes().starts_with(b".") {
            return refuse("it is hidden");
        }
        if part.eq_ignore_ascii_case(REVIEW_DIR) {
            return refuse("it is in a review folder");
        }
        if is_photos_library(part) {
            return refuse("it is in a Photos library");
        }
        parts.push(part.to_os_string());
    }
    if photo_kind(rel_path).is_none() {
        return refuse("it is not a photo");
    }
    match parts.pop() {
        // The manifest has to be able to take its place at the top of a batch.
        _ if parts.first().is_some_and(|p| p.eq_ignore_ascii_case(MANIFEST_FILE)) => refuse("the name is reserved"),
        Some(name) => Ok((parts, name)),
        None => refuse("it is empty"),
    }
}

/// A reject that passed every check, with its path as written to the manifest.
struct Planned {
    folders: Vec<OsString>,
    name: OsString,
    record: Record,
}

fn plan(root: &Dir, reject: &Reject, batch_free_path: &str) -> Result<Planned, FileError> {
    let (folders, name) = safe_parts(&reject.rel_path)?;
    let spot = Spot::new(root.descend(&folders)?, &name);
    let mut file = spot.open_file()?;
    let unchanged = |file: &fs::File| -> io::Result<bool> { Ok(fsops::stamp(&file.metadata()?) == reject.stamp) };
    if !unchanged(&file)? || ContentHash::copying(&mut file, &mut io::sink())? != reject.content_hash {
        return Err(FileError::Changed);
    }
    Ok(Planned {
        folders,
        name,
        record: Record::new(batch_free_path, reject.stamp, reject.content_hash),
    })
}

/// `rel_path` written with `/` between plain names, as manifests have it.
fn portable(rel_path: &Path) -> Result<String, FileError> {
    let (folders, name) = safe_parts(rel_path)?;
    let parts: Option<Vec<&str>> = folders.iter().chain([&name]).map(|p| p.to_str()).collect();
    let text = parts.map(|p| p.join("/"));
    // Rejects `./a`, `a//b` and the like, which name the same file in another way.
    text.filter(|text| rel_path.as_os_str() == text.as_str())
        .ok_or(FileError::UnsafePath("it is not written plainly, or not valid Unicode"))
}

fn apply_with(
    library: &Path,
    rejects: &[Reject],
    primitives: &Primitives,
    record: impl FnOnce(&Path) -> io::Result<()>,
) -> Result<ApplyReport, ApplyError> {
    let (real, root) = open_library(library).map_err(|refusal| match refusal {
        Refusal::Forbidden(reason) => ApplyError::Forbidden {
            path: library.to_path_buf(),
            reason,
        },
        Refusal::Io(source) => ApplyError::Library {
            path: library.to_path_buf(),
            source,
        },
    })?;

    let mut seen = HashSet::new();
    let first: Vec<bool> = rejects.iter().map(|r| seen.insert(r.rel_path.as_os_str())).collect();
    let checked: Vec<Result<Planned, FileError>> = rejects
        .par_iter()
        .zip(first)
        .map(|(reject, first)| {
            if !first {
                return Err(FileError::Duplicate);
            }
            plan(&root, reject, &portable(&reject.rel_path)?)
        })
        .collect();

    let mut report = ApplyReport {
        manifest_path: None,
        moved: Vec::new(),
        bytes_moved: 0,
        failed: Vec::new(),
    };
    let mut planned = Vec::new();
    for (reject, outcome) in rejects.iter().zip(checked) {
        match outcome {
            Ok(plan) => planned.push(plan),
            Err(error) => report.failed.push(Failure {
                rel_path: reject.rel_path.clone(),
                error,
            }),
        }
    }
    if planned.is_empty() {
        return Ok(report);
    }

    let review_error = |errno: Errno| ApplyError::Review {
        path: real.clone(),
        source: errno.into(),
    };
    let review = root.child_or_create(REVIEW_DIR.as_ref()).map_err(review_error)?;
    let (batch_name, batch) = claim_batch(&review, &timestamp()).map_err(review_error)?;
    let manifest_path = real.join(REVIEW_DIR).join(&batch_name).join(MANIFEST_FILE);

    let manifest = Manifest::new(batch_name, planned.iter().map(|p| p.record.clone()).collect());
    manifest
        .create(&batch, &[&review, &root])
        .map_err(|source| ApplyError::Manifest {
            path: manifest_path.clone(),
            source,
        })?;
    record(&manifest_path).map_err(|source| ApplyError::NotRecorded {
        path: manifest_path.clone(),
        source,
    })?;
    report.manifest_path = Some(manifest_path);

    for photo in planned {
        let rel_path = PathBuf::from(&photo.record.from);
        let size = photo.record.size;
        let outcome = (|| {
            let from = Spot::new(root.descend(&photo.folders)?, &photo.name);
            let to = Spot::new(batch.descend_or_create(&photo.folders)?, &photo.name);
            fsops::move_no_replace(&from, &to, photo.record.stamp(), photo.record.sha256, primitives)
        })();
        match outcome {
            Ok(()) => {
                report.bytes_moved += size;
                report.moved.push(rel_path);
            }
            Err(error) => report.failed.push(Failure { rel_path, error }),
        }
    }
    Ok(report)
}

/// Local date and time, which also sorts batches.
fn timestamp() -> String {
    jiff::ZonedDateTime::now().strftime("%Y%m%d-%H%M%S").to_string()
}

/// Creates a new folder named `stem`, or `stem-2` and so on. Creating is what claims the name.
fn claim_batch(review: &Dir, stem: &str) -> Result<(String, Dir), Errno> {
    for number in 1..10_000 {
        let name = match number {
            1 => stem.to_owned(),
            n => format!("{stem}-{n}"),
        };
        match review.create(name.as_ref()) {
            Ok(()) => return review.child(name.as_ref()).map(|dir| (name, dir)),
            Err(Errno::EXIST) => {}
            Err(errno) => return Err(errno),
        }
    }
    Err(Errno::EXIST)
}

/// What undo has to do about one photo of a manifest.
enum Step {
    /// Move it back; the stamp is that of the review file as checked.
    Restore(FileStamp),
    InPlace,
    Missing,
}

/// Looks at both places a photo can be. Changes nothing.
fn examine(root: &Dir, batch: &Dir, record: &Record) -> Result<Step, FileError> {
    let (folders, name) = safe_parts(Path::new(&record.from))?;
    let original = fsops::look(root, &folders, &name)?;
    let moved = fsops::look(batch, &folders, &name)?;
    match (original, moved) {
        (None, None) => Ok(Step::Missing),
        (None, Some(Entry::File(spot))) => match spot.holds(record.size, record.sha256)? {
            Some(stamp) => Ok(Step::Restore(stamp)),
            None => Err(FileError::Changed),
        },
        (None, Some(Entry::Other)) => Err(FileError::NotRegular),
        // What a move back, interrupted at its last step, leaves at the original path.
        (Some(Entry::File(stub)), Some(Entry::File(spot))) if record.size > 0 && stub.is_abandoned_reservation() => {
            match spot.holds(record.size, record.sha256)? {
                Some(stamp) => Ok(Step::Restore(stamp)),
                None => Err(FileError::Changed),
            }
        }
        (Some(Entry::File(_)), None) => Ok(Step::InPlace),
        (Some(Entry::Other), None) => Ok(Step::Missing),
        // Both places are taken. Fine only if the original is the photo itself.
        (Some(Entry::File(spot)), Some(_)) if spot.holds(record.size, record.sha256)?.is_some() => Ok(Step::InPlace),
        (Some(_), Some(_)) => Err(FileError::Exists),
    }
}

fn open_for_undo(library: &Path) -> Result<(PathBuf, Dir), UndoError> {
    open_library(library).map_err(|refusal| match refusal {
        Refusal::Forbidden(reason) => UndoError::Forbidden {
            path: library.to_path_buf(),
            reason,
        },
        Refusal::Io(source) => UndoError::Library {
            path: library.to_path_buf(),
            source,
        },
    })
}

fn undo_with(library: &Path, manifest_path: &Path, primitives: &Primitives) -> Result<UndoReport, UndoError> {
    let (real, root) = open_for_undo(library)?;
    let (manifest, batch) = manifest::open(&real, &root, manifest_path).map_err(|reason| UndoError::Manifest {
        path: manifest_path.to_path_buf(),
        reason,
    })?;

    let examined: Vec<Result<Step, FileError>> = manifest
        .files
        .par_iter()
        .map(|record| examine(&root, &batch, record))
        .collect();
    let mut steps = Vec::new();
    let mut conflicts = Vec::new();
    for (record, outcome) in manifest.files.iter().zip(examined) {
        match outcome {
            Ok(step) => steps.push((record, step)),
            Err(error) => conflicts.push(Failure {
                rel_path: PathBuf::from(&record.from),
                error,
            }),
        }
    }
    if !conflicts.is_empty() {
        return Err(UndoError::Conflicts(conflicts));
    }

    let mut report = UndoReport::default();
    // Folders photos were moved back into, with what was moved.
    let mut filled: HashMap<Vec<OsString>, (Dir, Vec<ContentHash>)> = HashMap::new();
    for (record, step) in steps {
        let rel_path = PathBuf::from(&record.from);
        match step {
            Step::InPlace => report.in_place.push(rel_path),
            Step::Missing => report.missing.push(rel_path),
            Step::Restore(stamp) => {
                let outcome = (|| {
                    let (folders, name) = safe_parts(&rel_path)?;
                    let from = Spot::new(batch.descend(&folders)?, &name);
                    let to = Spot::new(root.descend_or_create(&folders)?, &name);
                    to.clear_abandoned_reservation()?;
                    fsops::move_no_replace(&from, &to, stamp, record.sha256, primitives)?;
                    Ok::<_, FileError>((folders, to.dir))
                })();
                match outcome {
                    Ok((folders, dir)) => {
                        let (_, contents) = filled.entry(folders).or_insert_with(|| (dir, Vec::new()));
                        contents.push(record.sha256);
                        report.bytes_restored += record.size;
                        report.restored.push(rel_path);
                    }
                    Err(error) => report.failed.push(Failure { rel_path, error }),
                }
            }
        }
    }
    for (dir, contents) in filled.values() {
        // The photos are back: failing to tidy up after an earlier, interrupted run is not worth reporting.
        let _ = dir.remove_partials(contents);
    }
    for record in &manifest.files {
        // Likewise. Where it cannot be told whether a note is stale, it stays.
        let _ = remove_stale_notes(&root, &batch, record);
    }
    Ok(report)
}

/// Removes the notes that a move of this photo, killed before it could do so, left behind. Only once the photo
/// has been read whole at its original path: the note for that path, and the one for its place in the batch if
/// nothing is there or the photo is. A note beside anything else, such as an empty file, stays.
fn remove_stale_notes(root: &Dir, batch: &Dir, record: &Record) -> Result<(), FileError> {
    let (folders, name) = safe_parts(Path::new(&record.from))?;
    let original = Spot::new(root.descend(&folders)?, &name);
    let moved = match batch.descend(&folders) {
        Ok(dir) => Some(Spot::new(dir, &name)).filter(Spot::has_note),
        Err(Errno::NOENT) => None,
        Err(errno) => return Err(errno.into()),
    };
    // An empty photo could not be told from a reservation. Without notes there is nothing to read the photo for.
    if record.size == 0 || !(original.has_note() || moved.is_some()) {
        return Ok(());
    }
    if original.holds(record.size, record.sha256)?.is_none() {
        return Ok(());
    }
    original.remove_note()?;
    if let Some(moved) = moved
        && (!moved.exists()? || moved.holds(record.size, record.sha256)?.is_some())
    {
        moved.remove_note()?;
    }
    Ok(())
}

#[cfg(test)]
mod tests;
