//! Where photos come from (PRD §5): a folder or an Apple Photos library. [`analyze_source`] lists either one,
//! skips what has not changed and analyses the rest, so that [`crate::group`] never needs to know the source:
//! group with `Candidate::new(&item.rel_path, &analysis)`.

use std::collections::{HashMap, HashSet};
use std::fs;
use std::io::{self, ErrorKind};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::analyze::{self, Analysis, AnalyzeError, BatchError, Options};
use crate::meta::TimeSource;
use crate::photos_source::{self, FileKind, PhotosError};
use crate::scan::{self, FileStamp, ScanError, ScanProblem};
use crate::thumbs::ThumbError;
use crate::time::unix_nanos;

/// A library of photos. It is only ever read.
#[derive(Debug, Clone)]
pub enum Source {
    Folder {
        root: PathBuf,
    },
    /// An Apple Photos library. `cache_dir`, in the app's data directory, receives a temporary copy of its
    /// database (see [`photos_source::read`]).
    Photos {
        library: PathBuf,
        cache_dir: PathBuf,
    },
}

/// One photo with a file on this machine.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Item {
    /// Identifies the photo across re-scans: the relative path in a folder, the asset UUID in Photos.
    pub key: String,
    /// The file, relative to [`Scanned::root`].
    pub rel_path: PathBuf,
    /// The file itself.
    pub path: PathBuf,
    /// Store this once the photo is analysed, and pass it back on the next scan.
    pub stamp: ChangeStamp,
    /// Replaces the time found in the file: Photos knows it from the asset, and renditions may carry none.
    pub captured_at_ms: Option<i64>,
    /// Whether this is the photo or a smaller rendition of it (PRD P3).
    pub kind: FileKind,
    pub asset_uuid: Option<String>,
}

/// What tells a changed photo apart (PRD F2, P7).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChangeStamp {
    /// Differs when, say, a downloaded original takes the place of a rendition.
    pub rel_path: PathBuf,
    pub file: FileStamp,
    /// For Apple Photos only.
    pub asset: Option<AssetStamp>,
}

/// What the Photos database says about the age of an asset.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AssetStamp {
    pub uuid: String,
    pub modified_at_ms: Option<i64>,
    pub captured_at_ms: Option<i64>,
}

/// Numbers to show to the user. `total = local + not_downloaded + hidden`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Counts {
    /// Photos in the library; in Photos, those not in the trash.
    pub total: usize,
    /// Photos with a file on this machine that are listed in [`Scanned::items`].
    pub local: usize,
    /// Photos only: neither the original nor a rendition is here.
    pub not_downloaded: usize,
    /// Photos only: hidden assets, which are left alone.
    pub hidden: usize,
    /// Of `local`, HEIC photos that cannot be read without a converter (PRD S1).
    pub unsupported: usize,
    /// Folder: entries that could not be read (see [`Scanned::problems`]). Photos: database rows without a
    /// usable id, and stored locations that were not followed. Not necessarily part of `total`.
    pub problems: usize,
}

/// What happened to one photo.
#[derive(Debug)]
pub enum Outcome {
    /// Its stamp equals the previous one: keep what is stored.
    Unchanged,
    Analyzed(Box<Analysis>),
    /// Drop anything stored for it and do not store its stamp, so that it is tried again.
    Failed(AnalyzeError),
}

#[derive(Debug)]
pub struct ItemResult {
    pub item: Item,
    pub outcome: Outcome,
}

/// The result of [`analyze_source`].
#[derive(Debug)]
pub struct Scanned {
    /// The library, with symlinks resolved.
    pub root: PathBuf,
    /// Ordered by relative path in a folder, by capture time in Photos.
    pub items: Vec<ItemResult>,
    /// Keys of the previous scan that are no longer local, visible photos of this library, sorted. Keys below
    /// an unreadable folder are not listed: nothing is known about them.
    pub gone: Vec<String>,
    pub counts: Counts,
    /// Folder entries that could not be read.
    pub problems: Vec<ScanProblem>,
}

/// Reported by [`analyze_source`]: once before the first photo (`done` 0), then after each.
#[derive(Debug)]
pub struct Progress<'a> {
    pub done: usize,
    /// Photos to analyse; unchanged ones are not among them.
    pub total: usize,
    pub unchanged: usize,
    /// Why the latest photo failed.
    pub error: Option<&'a AnalyzeError>,
    /// Why the latest photo has no thumbnail although it was analysed.
    pub thumbnail_error: Option<&'a ThumbError>,
}

/// Why a source could not be scanned at all.
#[derive(Debug, thiserror::Error)]
pub enum SourceError {
    #[error(transparent)]
    Folder(#[from] ScanError),
    #[error(transparent)]
    Photos(#[from] PhotosError),
    #[error("will not write thumbnails to {0}: it is inside the library")]
    ThumbnailsInLibrary(PathBuf),
    #[error(transparent)]
    Batch(#[from] BatchError),
}

struct Listing {
    root: PathBuf,
    items: Vec<Item>,
    counts: Counts,
    problems: Vec<ScanProblem>,
}

/// Lists `source`, analyses every photo whose stamp differs from the one in `previous` (by [`Item::key`]) and
/// makes thumbnails if [`Options::thumbnails`] is set. Blocks: call it off any async executor.
pub fn analyze_source(
    source: &Source,
    previous: &HashMap<String, ChangeStamp>,
    options: &Options,
    mut on_progress: impl FnMut(Progress<'_>) + Send,
) -> Result<Scanned, SourceError> {
    let mut listing = match source {
        Source::Folder { root } => list_folder(root)?,
        Source::Photos { library, cache_dir } => list_photos(library, cache_dir)?,
    };
    if let Some(cache) = &options.thumbnails
        && cache.dir().starts_with(&listing.root)
    {
        return Err(SourceError::ThumbnailsInLibrary(cache.dir().to_path_buf()));
    }

    let changed: Vec<bool> = listing
        .items
        .iter()
        .map(|item| previous.get(&item.key) != Some(&item.stamp))
        .collect();
    let paths: Vec<&Path> = listing
        .items
        .iter()
        .zip(&changed)
        .filter(|(_, changed)| **changed)
        .map(|(item, _)| item.path.as_path())
        .collect();
    let total = paths.len();
    let unchanged = listing.items.len() - total;
    on_progress(Progress {
        done: 0,
        total,
        unchanged,
        error: None,
        thumbnail_error: None,
    });
    let mut analysed = analyze::analyze_batch(&paths, options, |p| {
        on_progress(Progress {
            done: p.done,
            total,
            unchanged,
            error: p.outcome.as_ref().err(),
            thumbnail_error: p.thumbnail_error,
        });
    })?
    .into_iter();

    let gone = gone(previous, &listing);
    let items: Vec<ItemResult> = listing
        .items
        .into_iter()
        .zip(changed)
        .map(|(mut item, changed)| {
            let outcome = match changed.then(|| analysed.next()).flatten() {
                None => Outcome::Unchanged,
                Some(Err(error)) => {
                    listing.counts.unsupported += usize::from(matches!(error, AnalyzeError::Unsupported(_)));
                    Outcome::Failed(error)
                }
                Some(Ok(mut analysis)) => {
                    // As read, in case the file changed after it was listed.
                    item.stamp.file = analysis.stamp;
                    if let Some(taken) = item.captured_at_ms {
                        analysis.captured_at_ms = taken;
                        analysis.time_source = TimeSource::Asset;
                    }
                    Outcome::Analyzed(Box::new(analysis))
                }
            };
            ItemResult { item, outcome }
        })
        .collect();

    Ok(Scanned {
        root: listing.root,
        items,
        gone,
        counts: listing.counts,
        problems: listing.problems,
    })
}

fn gone(previous: &HashMap<String, ChangeStamp>, listing: &Listing) -> Vec<String> {
    let present: HashSet<&str> = listing.items.iter().map(|item| item.key.as_str()).collect();
    let unknown = |stamp: &ChangeStamp| {
        listing
            .problems
            .iter()
            // The empty path of a broken-off root listing is a prefix of everything.
            .any(|problem| stamp.rel_path.starts_with(&problem.rel_path))
    };
    let mut gone: Vec<String> = previous
        .iter()
        .filter(|(key, stamp)| !present.contains(key.as_str()) && !unknown(stamp))
        .map(|(key, _)| key.clone())
        .collect();
    gone.sort();
    gone
}

fn list_folder(root: &Path) -> Result<Listing, ScanError> {
    let report = scan::scan(root)?;
    let root = fs::canonicalize(root).map_err(|source| ScanError::Io {
        path: root.to_path_buf(),
        source,
    })?;
    let mut problems = report.problems;
    let mut files = report.files;
    files.extend(report.heic);
    files.sort_by(|a, b| a.rel_path.cmp(&b.rel_path));

    let mut items = Vec::with_capacity(files.len());
    for file in files {
        // Keys are stored as text. macOS only has UTF-8 names.
        let Some(key) = file.rel_path.to_str() else {
            problems.push(ScanProblem {
                error: io::Error::new(ErrorKind::InvalidData, "the file name is not UTF-8"),
                rel_path: file.rel_path,
            });
            continue;
        };
        items.push(Item {
            key: key.to_owned(),
            path: root.join(&file.rel_path),
            stamp: ChangeStamp {
                rel_path: file.rel_path.clone(),
                file: file.stamp(),
                asset: None,
            },
            rel_path: file.rel_path,
            captured_at_ms: None,
            kind: FileKind::Original,
            asset_uuid: None,
        });
    }
    let counts = Counts {
        total: items.len(),
        local: items.len(),
        problems: problems.len(),
        ..Counts::default()
    };
    Ok(Listing {
        root,
        items,
        counts,
        problems,
    })
}

fn list_photos(library: &Path, cache_dir: &Path) -> Result<Listing, PhotosError> {
    let found = photos_source::read(library, cache_dir)?;
    let mut counts = Counts {
        total: found.counts.total,
        problems: found.counts.unusable_rows + found.counts.refused_paths,
        ..Counts::default()
    };
    let mut items = Vec::new();
    for asset in found.assets {
        // Hidden photos stay out of thumbnails, review and albums.
        if asset.hidden {
            counts.hidden += 1;
            continue;
        }
        let Some(file) = asset.file else {
            counts.not_downloaded += 1;
            continue;
        };
        let rel_path = file
            .path
            .strip_prefix(&found.library)
            .map_err(|_| PhotosError::OutsideLibrary(file.path.clone()))?
            .to_path_buf();
        items.push(Item {
            key: asset.uuid.clone(),
            stamp: ChangeStamp {
                rel_path: rel_path.clone(),
                file: FileStamp {
                    size: file.size,
                    mtime_nanos: unix_nanos(file.mtime),
                },
                asset: Some(AssetStamp {
                    uuid: asset.uuid.clone(),
                    modified_at_ms: asset.modified_at_ms,
                    captured_at_ms: asset.captured_at_ms,
                }),
            },
            rel_path,
            path: file.path,
            captured_at_ms: asset.captured_at_ms,
            kind: file.kind,
            asset_uuid: Some(asset.uuid),
        });
    }
    counts.local = items.len();
    Ok(Listing {
        root: found.library,
        items,
        counts,
        problems: Vec::new(),
    })
}
