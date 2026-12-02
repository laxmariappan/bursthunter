//! Lists the photos in a folder library (PRD F2). Read-only.

use std::ffi::OsStr;
use std::fs;
use std::io::{self, ErrorKind};
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use crate::time::unix_nanos;

/// Name of the folder inside a library that receives rejected photos. Never scanned.
pub const REVIEW_DIR: &str = "_bursthunter_review";

/// A photo file found by [`scan`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileEntry {
    /// Relative to the scanned root.
    pub rel_path: PathBuf,
    /// In bytes.
    pub size: u64,
    /// As precise as the file system records it.
    pub mtime: SystemTime,
}

impl FileEntry {
    /// `mtime` as nanoseconds since the Unix epoch: the value to store and compare on a re-scan.
    pub fn mtime_nanos(&self) -> i64 {
        unix_nanos(self.mtime)
    }

    /// Compare with the stamp stored from an earlier analysis: if equal, the file need not be analysed again.
    pub fn stamp(&self) -> FileStamp {
        FileStamp {
            size: self.size,
            mtime_nanos: self.mtime_nanos(),
        }
    }
}

/// Size and modification time: together with the path, what tells a changed file apart (PRD F2).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
pub struct FileStamp {
    /// In bytes.
    pub size: u64,
    /// Nanoseconds since the Unix epoch.
    pub mtime_nanos: i64,
}

/// What [`scan`] found. Every list is sorted by relative path.
#[derive(Debug, Default)]
pub struct ScanReport {
    /// `.jpg`, `.jpeg`, `.png` and `.webp` files, in any letter case.
    pub files: Vec<FileEntry>,
    /// `.heic` and `.heif` files: unsupported unless converted first (PRD S1).
    pub heic: Vec<FileEntry>,
    /// Entries that could not be read. Photos below these paths are unknown, not gone.
    pub problems: Vec<ScanProblem>,
}

/// An entry below the root that could not be read.
#[derive(Debug)]
pub struct ScanProblem {
    /// Relative to the scanned root; empty if listing the root itself broke off part way.
    pub rel_path: PathBuf,
    pub error: io::Error,
}

/// Why a folder could not be scanned at all.
#[derive(Debug, thiserror::Error)]
pub enum ScanError {
    #[error("{0} does not exist")]
    NotFound(PathBuf),
    #[error("permission denied reading {0}")]
    PermissionDenied(PathBuf),
    #[error("{0} is not a folder")]
    NotADirectory(PathBuf),
    #[error("{0} is part of a Photos library; add it as an Apple Photos source")]
    PhotosLibrary(PathBuf),
    #[error("cannot read {path}: {source}")]
    Io { path: PathBuf, source: io::Error },
}

impl ScanError {
    fn reading(path: &Path, source: io::Error) -> Self {
        let path = path.to_path_buf();
        match source.kind() {
            ErrorKind::NotFound => Self::NotFound(path),
            ErrorKind::PermissionDenied => Self::PermissionDenied(path),
            ErrorKind::NotADirectory => Self::NotADirectory(path),
            _ => Self::Io { path, source },
        }
    }
}

enum Found {
    Directory(PathBuf),
    Photo(FileEntry),
    Heic(FileEntry),
    Ignored,
}

/// Walks `root` recursively and lists its photos.
///
/// Hidden entries, [`REVIEW_DIR`] folders and `*.photoslibrary` packages are skipped. Symlinks below the root
/// are not followed, so the walk cannot leave the library or loop. `root` itself may be a symlink.
pub fn scan(root: &Path) -> Result<ScanReport, ScanError> {
    let real_root = fs::canonicalize(root).map_err(|e| ScanError::reading(root, e))?;
    if real_root.iter().any(is_photos_library) {
        return Err(ScanError::PhotosLibrary(root.to_path_buf()));
    }

    let mut report = ScanReport::default();
    let mut pending = vec![PathBuf::new()];
    while let Some(dir) = pending.pop() {
        let entries = match fs::read_dir(real_root.join(&dir)) {
            Ok(entries) => entries,
            Err(error) if dir.as_os_str().is_empty() => return Err(ScanError::reading(root, error)),
            Err(error) => {
                report.problems.push(ScanProblem { rel_path: dir, error });
                continue;
            }
        };
        for entry in entries {
            let entry = match entry {
                Ok(entry) => entry,
                Err(error) => {
                    report.problems.push(ScanProblem {
                        rel_path: dir.clone(),
                        error,
                    });
                    continue;
                }
            };
            let rel_path = dir.join(entry.file_name());
            match inspect(&entry, &rel_path) {
                Ok(Found::Directory(path)) => pending.push(path),
                Ok(Found::Photo(file)) => report.files.push(file),
                Ok(Found::Heic(file)) => report.heic.push(file),
                Ok(Found::Ignored) => {}
                Err(error) => report.problems.push(ScanProblem { rel_path, error }),
            }
        }
    }

    report.files.sort_by(|a, b| a.rel_path.cmp(&b.rel_path));
    report.heic.sort_by(|a, b| a.rel_path.cmp(&b.rel_path));
    report.problems.sort_by(|a, b| a.rel_path.cmp(&b.rel_path));
    Ok(report)
}

pub(crate) enum PhotoKind {
    Image,
    Heic,
}

/// What a file name says it holds; `None` if it is not a photo.
pub(crate) fn photo_kind(path: &Path) -> Option<PhotoKind> {
    match path.extension()?.to_str()?.to_ascii_lowercase().as_str() {
        "jpg" | "jpeg" | "png" | "webp" => Some(PhotoKind::Image),
        "heic" | "heif" => Some(PhotoKind::Heic),
        _ => None,
    }
}

/// Whether `path` is, or leads through links into, a Photos library. Nothing is created: call this before
/// writing anywhere the user chose.
pub fn leads_into_photos_library(path: &Path) -> io::Result<bool> {
    let resolved = crate::paths::resolve(path).map_err(|(_, source)| source)?;
    Ok(resolved.iter().any(is_photos_library))
}

/// Whether a file or folder name is that of a Photos library package.
pub(crate) fn is_photos_library(name: &OsStr) -> bool {
    name.to_string_lossy().to_lowercase().ends_with(".photoslibrary")
}

fn inspect(entry: &fs::DirEntry, rel_path: &Path) -> io::Result<Found> {
    let name = entry.file_name();
    if name.as_encoded_bytes().starts_with(b".") {
        return Ok(Found::Ignored);
    }
    // Neither call follows symlinks, so a link is neither a directory nor a file here.
    let kind = entry.file_type()?;
    if kind.is_dir() {
        let skipped = name.eq_ignore_ascii_case(REVIEW_DIR) || is_photos_library(&name);
        return Ok(if skipped {
            Found::Ignored
        } else {
            Found::Directory(rel_path.to_path_buf())
        });
    }
    let found: fn(FileEntry) -> Found = match photo_kind(rel_path) {
        Some(PhotoKind::Image) if kind.is_file() => Found::Photo,
        Some(PhotoKind::Heic) if kind.is_file() => Found::Heic,
        _ => return Ok(Found::Ignored),
    };
    let metadata = entry.metadata()?;
    Ok(found(FileEntry {
        rel_path: rel_path.to_path_buf(),
        size: metadata.len(),
        mtime: metadata.modified()?,
    }))
}
