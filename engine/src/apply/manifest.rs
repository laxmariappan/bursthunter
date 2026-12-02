//! `manifest.json`: which photos a batch moves, written before any of them does.

use std::collections::HashSet;
use std::fs;
use std::io::{self, Read, Write};
use std::path::Path;

use rustix::io::Errno;
use serde::{Deserialize, Serialize};

use super::fsops::{Dir, Spot};
use super::portable;
use crate::hash::ContentHash;
use crate::scan::{FileStamp, REVIEW_DIR, is_photos_library};

pub(super) const MANIFEST_FILE: &str = "manifest.json";
const VERSION: u32 = 1;
/// Room for about a million photos.
const MAX_BYTES: u64 = 256 * 1024 * 1024;

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Manifest {
    version: u32,
    batch: String,
    pub(super) files: Vec<Record>,
}

/// One photo. Paths are relative to the library root, with `/` between names.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Record {
    pub(super) from: String,
    to: String,
    pub(super) size: u64,
    mtime_nanos: i64,
    pub(super) sha256: ContentHash,
}

impl Record {
    /// `to` is filled in once the batch has a name.
    pub(super) fn new(from: &str, stamp: FileStamp, sha256: ContentHash) -> Self {
        Self {
            from: from.to_owned(),
            to: String::new(),
            size: stamp.size,
            mtime_nanos: stamp.mtime_nanos,
            sha256,
        }
    }

    pub(super) fn stamp(&self) -> FileStamp {
        FileStamp {
            size: self.size,
            mtime_nanos: self.mtime_nanos,
        }
    }
}

fn destination(batch: &str, from: &str) -> String {
    format!("{REVIEW_DIR}/{batch}/{from}")
}

impl Manifest {
    pub(super) fn new(batch: String, mut files: Vec<Record>) -> Self {
        for record in &mut files {
            record.to = destination(&batch, &record.from);
        }
        Self {
            version: VERSION,
            batch,
            files,
        }
    }

    /// Writes the manifest into the new folder `batch` and does not return before it is on disk, along with
    /// the folders leading to it.
    pub(super) fn create(&self, batch: &Dir, parents: &[&Dir]) -> io::Result<()> {
        let bytes = serde_json::to_vec_pretty(self)?;
        // A manifest that undo would not read must not be acted on.
        if bytes.len() as u64 > MAX_BYTES {
            return Err(io::Error::other("the batch is too large for one manifest"));
        }
        let mut file = batch.create_file(MANIFEST_FILE.as_ref())?;
        file.write_all(&bytes)?;
        batch.sync()?;
        parents.iter().try_for_each(|dir| dir.sync())?;
        // Last: on macOS this is what flushes the drive's cache.
        file.sync_all()
    }

    /// Everything the manifest says is checked against where it was found.
    fn validate(&self, batch: &str) -> Result<(), String> {
        if self.version != VERSION {
            return Err(format!("version {} is not supported", self.version));
        }
        if self.batch != batch {
            return Err(format!("it belongs to batch {:?}", self.batch));
        }
        let mut seen = HashSet::new();
        for record in &self.files {
            let from = &record.from;
            portable(Path::new(from)).map_err(|error| format!("{from:?}: {error}"))?;
            if record.to != destination(batch, from) {
                return Err(format!("{from:?} has the destination {:?}", record.to));
            }
            if !seen.insert(from) {
                return Err(format!("{from:?} is listed twice"));
            }
        }
        Ok(())
    }
}

/// The batch's name, if `path` is where the manifest of one of the library's batches belongs.
fn batch_name<'a>(real_root: &Path, path: &'a Path) -> Result<&'a str, String> {
    let misplaced = || format!("it is not {REVIEW_DIR}/<batch>/{MANIFEST_FILE} of this library");
    let batch_dir = path.parent().ok_or_else(misplaced)?;
    let review_dir = batch_dir.parent().ok_or_else(misplaced)?;
    let library = review_dir.parent().ok_or_else(misplaced)?;
    let batch_name = batch_dir.file_name().and_then(|n| n.to_str()).ok_or_else(misplaced)?;
    let placed = path.file_name().is_some_and(|n| n == MANIFEST_FILE)
        && review_dir.file_name().is_some_and(|n| n == REVIEW_DIR)
        && !batch_name.starts_with('.')
        && !is_photos_library(batch_name.as_ref())
        && fs::canonicalize(library).is_ok_and(|real| real == real_root);
    if !placed {
        return Err(misplaced());
    }
    Ok(batch_name)
}

/// Whether a name on the way to the manifest at `path` does not exist. Links are not followed: one in the way is
/// an error, as is anything else that keeps us from looking.
pub(super) fn is_gone(real_root: &Path, root: &Dir, path: &Path) -> Result<bool, String> {
    let batch_name = batch_name(real_root, path)?;
    let found = root
        .child(REVIEW_DIR.as_ref())
        .and_then(|review| review.child(batch_name.as_ref()))
        .and_then(|batch| Spot::new(batch, MANIFEST_FILE.as_ref()).exists());
    match found {
        Ok(found) => Ok(!found),
        Err(Errno::NOENT) => Ok(true),
        Err(errno) => Err(format!("cannot look for it: {errno}")),
    }
}

/// Reads and validates the manifest at `path`, which must be one of the library's batches, and opens that
/// batch's folder. `real_root` and `root` are the library.
pub(super) fn open(real_root: &Path, root: &Dir, path: &Path) -> Result<(Manifest, Dir), String> {
    let batch_name = batch_name(real_root, path)?;
    // From the library down, without following symlinks, whatever `path` went through.
    let batch = root
        .child(REVIEW_DIR.as_ref())
        .and_then(|review| review.child(batch_name.as_ref()))
        .map_err(|errno| format!("cannot open the batch folder: {errno}"))?;
    let file = Spot::new(batch.clone(), MANIFEST_FILE.as_ref())
        .open_file()
        .map_err(|error| error.to_string())?;
    let mut bytes = Vec::new();
    file.take(MAX_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(|error| error.to_string())?;
    if bytes.len() as u64 > MAX_BYTES {
        return Err("it is too large".to_owned());
    }
    let manifest: Manifest = serde_json::from_slice(&bytes).map_err(|error| error.to_string())?;
    manifest.validate(batch_name)?;
    Ok((manifest, batch))
}
