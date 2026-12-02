//! Lists the photos of an Apple Photos library (PRD P2, P3, P4, P7).
//!
//! The `.photoslibrary` package is **only ever read**. Nothing is created, changed, moved or locked inside it:
//! the database is copied (with its `-wal` and `-shm` files) into the caller's cache directory, only that copy
//! is opened, read-only, and the copy is removed before [`read`] returns. A copy left by a killed process is
//! removed by the next [`read`] or [`sweep`].
//!
//! The database schema is private and changes between macOS versions, so the asset table and its columns are
//! looked up at run time; anything missing is a [`PhotosError`], never a guess.
//!
//! The returned names and dates are personal data: do not log them.

mod files;
mod schema;
mod snapshot;

use std::fs;
use std::io::{self, ErrorKind};
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use crate::paths;
use crate::scan::is_photos_library;

pub use schema::AssetTable;
#[cfg(feature = "fixtures")]
pub(crate) use schema::CORE_DATA_EPOCH_SECS;
pub(crate) use schema::is_uuid;

/// The database, relative to the library.
pub const DATABASE: &str = "database/Photos.sqlite";
/// Where originals are kept, relative to the library.
pub const ORIGINALS: &str = "originals";
/// Where Photos keeps its smaller renditions, relative to the library.
pub const DERIVATIVES: &str = "resources/derivatives";

/// One photo that is not in the trash.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Asset {
    /// Always in the 8-4-4-4-12 hexadecimal form.
    pub uuid: String,
    /// As stored. Untrusted: use [`Asset::file`] to reach the photo.
    pub directory: String,
    /// As stored. Untrusted: use [`Asset::file`] to reach the photo.
    pub filename: String,
    /// Milliseconds since the Unix epoch.
    pub captured_at_ms: Option<i64>,
    /// Milliseconds since the Unix epoch. A re-scan compares this per UUID (PRD P7).
    pub modified_at_ms: Option<i64>,
    /// As the database has it, for the original; 0 if unknown.
    pub width: u32,
    pub height: u32,
    pub hidden: bool,
    /// What can be read on this machine; `None` if the photo is not downloaded.
    pub file: Option<LocalFile>,
}

/// A file inside the library that holds an asset's picture.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LocalFile {
    /// Canonical, and inside the library's [`ORIGINALS`] or [`DERIVATIVES`].
    pub path: PathBuf,
    pub kind: FileKind,
    pub size: u64,
    pub mtime: SystemTime,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FileKind {
    Original,
    /// The largest local rendition, used when the original cannot be (PRD P3).
    Derivative,
}

/// Numbers to show to the user. `total = originals + derivatives + not_downloaded`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Counts {
    /// Photos that are not in the trash.
    pub total: usize,
    pub originals: usize,
    pub derivatives: usize,
    pub not_downloaded: usize,
    /// Of `total`, those marked hidden.
    pub hidden: usize,
    /// Videos and other assets that are not photos; not part of `total`.
    pub skipped_non_images: usize,
    /// Rows without a usable UUID; not part of `total`.
    pub unusable_rows: usize,
    /// Photos whose stored location leads outside [`ORIGINALS`] (for example files that Photos only references)
    /// and was not followed. They are still part of `total`.
    pub refused_paths: usize,
}

impl Counts {
    /// Photos with a file on this machine.
    pub fn local(&self) -> usize {
        self.originals + self.derivatives
    }
}

/// What [`read`] found.
#[derive(Debug, Clone)]
pub struct Listing {
    /// The library, with symlinks resolved.
    pub library: PathBuf,
    pub table: AssetTable,
    /// Ordered by capture time, then UUID.
    pub assets: Vec<Asset>,
    pub counts: Counts,
}

/// Why a library could not be read.
#[derive(Debug, thiserror::Error)]
pub enum PhotosError {
    #[error("there is no Photos library at {0}")]
    NotFound(PathBuf),
    #[error("{0} is not a Photos library (a folder whose name ends in .photoslibrary)")]
    NotALibrary(PathBuf),
    /// PRD P4. On macOS this is usually missing Full Disk Access.
    #[error("not allowed to read the Photos library at {library}: {source}")]
    PermissionDenied { library: PathBuf, source: io::Error },
    #[error("{0} has no database/Photos.sqlite")]
    NoDatabase(PathBuf),
    #[error("the Photos database kept changing while it was copied; try again when Photos is idle")]
    Busy,
    #[error("will not copy the database to {0}: it is inside a Photos library")]
    ForbiddenCache(PathBuf),
    /// The database, `originals/` or the renditions are links to somewhere else.
    #[error("{0} leads outside the Photos library")]
    OutsideLibrary(PathBuf),
    #[error("cannot use {path}: {source}")]
    Io { path: PathBuf, source: io::Error },
    #[error("cannot read the copy of the Photos database: {0}")]
    Database(#[from] rusqlite::Error),
    #[error("unsupported Photos database: it has neither a ZASSET nor a ZGENERICASSET table")]
    NoAssetTable,
    #[error("unsupported Photos database: {table} lacks the columns {}", columns.join(", "))]
    MissingColumns {
        table: &'static str,
        columns: Vec<&'static str>,
    },
}

/// Lists the photos of `library` that are not in the trash, and finds their files.
///
/// `cache_dir` (in the app's data directory) receives a temporary copy of the database; it is created if needed
/// and must not be inside a Photos library.
pub fn read(library: &Path, cache_dir: &Path) -> Result<Listing, PhotosError> {
    let root = open_library(library)?;
    let cache = open_cache(cache_dir)?;
    let snapshot = snapshot::take(&root, &cache)?;
    let rows = schema::read(snapshot.database())?;
    drop(snapshot);

    let mut counts = Counts {
        skipped_non_images: rows.skipped_non_images,
        unusable_rows: rows.unusable,
        ..Counts::default()
    };
    let mut finder = files::Finder::new(&root)?;
    let mut assets = rows.assets;
    for asset in &mut assets {
        let found = finder.find(&asset.uuid, &asset.directory, &asset.filename)?;
        counts.total += 1;
        counts.hidden += usize::from(asset.hidden);
        counts.refused_paths += usize::from(found.refused);
        match found.file.as_ref().map(|file| file.kind) {
            Some(FileKind::Original) => counts.originals += 1,
            Some(FileKind::Derivative) => counts.derivatives += 1,
            None => counts.not_downloaded += 1,
        }
        asset.file = found.file;
    }
    assets.sort_by(|a, b| (a.captured_at_ms, &a.uuid).cmp(&(b.captured_at_ms, &b.uuid)));

    Ok(Listing {
        library: root,
        table: rows.table,
        assets,
        counts,
    })
}

/// Removes the database copies that killed processes left in `cache_dir`, and says how many. Copies in use, by
/// this process or another, are left alone. [`read`] does this itself; call it when the app starts too, so that
/// no copy stays until the next scan.
pub fn sweep(cache_dir: &Path) -> Result<usize, PhotosError> {
    let cache = check_cache(cache_dir)?;
    if !cache.is_dir() {
        return Ok(0);
    }
    snapshot::sweep(&cache)
}

/// An I/O error met while reading inside `library`.
fn library_error(library: &Path, path: &Path, source: io::Error) -> PhotosError {
    if source.kind() == ErrorKind::PermissionDenied {
        PhotosError::PermissionDenied {
            library: library.to_path_buf(),
            source,
        }
    } else {
        PhotosError::Io {
            path: path.to_path_buf(),
            source,
        }
    }
}

fn open_library(library: &Path) -> Result<PathBuf, PhotosError> {
    let failed = |source: io::Error| match source.kind() {
        ErrorKind::NotFound => PhotosError::NotFound(library.to_path_buf()),
        _ => library_error(library, library, source),
    };
    let root = fs::canonicalize(library).map_err(failed)?;
    let named = root.file_name().is_some_and(is_photos_library);
    if !named || !fs::metadata(&root).map_err(failed)?.is_dir() {
        return Err(PhotosError::NotALibrary(library.to_path_buf()));
    }
    Ok(root)
}

/// The physical location of `dir`, created if needed. Nothing is created if it is refused.
fn open_cache(dir: &Path) -> Result<PathBuf, PhotosError> {
    let resolved = check_cache(dir)?;
    fs::create_dir_all(&resolved).map_err(|source| PhotosError::Io {
        path: resolved.clone(),
        source,
    })?;
    // Again, now that all of it exists.
    check_cache(&resolved)
}

fn check_cache(dir: &Path) -> Result<PathBuf, PhotosError> {
    let resolved = paths::resolve(dir).map_err(|(path, source)| PhotosError::Io { path, source })?;
    if resolved.iter().any(is_photos_library) {
        return Err(PhotosError::ForbiddenCache(resolved));
    }
    Ok(resolved)
}
