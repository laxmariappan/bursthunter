//! Finds and opens the file behind an image URL (PRD F11, F12). A request names only a photo's id; where the
//! file is comes from the database and is opened through `bursthunter_engine::serve`, which trusts none of it.

use std::fs::{self, File};
use std::io::{self, ErrorKind};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::UNIX_EPOCH;

use bursthunter_engine::analyze::Options;
use bursthunter_engine::convert::Sips;
use bursthunter_engine::hash::{ContentHash, ParseHashError};
use bursthunter_engine::serve::{self, Format, LibraryLayout};
use bursthunter_engine::thumbs::{CacheError, ThumbCache, ThumbError};
use laravel::task;
use tokio::sync::Semaphore;

use crate::config::data::DataDir;
use crate::models::{Library, LibraryKind, Photo};

/// Making a missing thumbnail decodes a whole photo, and a review page asks for many at once.
static MAKING: Semaphore = Semaphore::const_new(2);

/// An opened file that may be sent.
pub struct Image {
    pub file: File,
    pub content_type: &'static str,
    /// Changes when the picture does.
    pub version: String,
}

#[derive(Debug, thiserror::Error)]
enum Unavailable {
    #[error("the file of a moved photo is not in its place")]
    Moved,
    #[error(transparent)]
    File(#[from] io::Error),
    #[error(transparent)]
    Hash(#[from] ParseHashError),
    #[error(transparent)]
    Cache(#[from] CacheError),
    #[error(transparent)]
    Thumbnail(#[from] ThumbError),
}

#[derive(Clone)]
struct Wanted {
    data: DataDir,
    library_id: i64,
    library: PathBuf,
    layout: LibraryLayout,
    rel_path: PathBuf,
    content_hash: String,
    /// Moved out of a folder library. Apple Photos photos stay where they are when applied.
    moved: bool,
}

/// The cached thumbnail, made again from the photo if it is gone. `None` if there is nothing safe to show.
pub async fn thumbnail(photo: Photo, library: Library) -> laravel::Result<Option<Image>> {
    find_or_make(Wanted::new(photo, library), Wanted::thumbnail).await
}

/// The photo itself, or the JPEG copy of a HEIC photo.
pub async fn full(photo: Photo, library: Library) -> laravel::Result<Option<Image>> {
    find_or_make(Wanted::new(photo, library), Wanted::full).await
}

/// `find` says `Ok(None)` when what it needs is not in the cache.
type Find = fn(&Wanted) -> Result<Option<Image>, Unavailable>;

async fn find_or_make(wanted: Wanted, find: Find) -> laravel::Result<Option<Image>> {
    let first = wanted.clone();
    match task::spawn_blocking(move || find(&first)).await? {
        Ok(None) => {}
        found => return Ok(shown(found)),
    }
    let permit = MAKING.acquire().await?;
    let found = task::spawn_blocking(move || {
        let _permit = permit;
        wanted.restore()?;
        find(&wanted)
    })
    .await?;
    Ok(shown(found))
}

#[derive(Clone, Copy)]
enum Cached {
    Thumbnail,
    /// Of a HEIC photo, full size.
    Converted,
}

impl Wanted {
    fn new(photo: Photo, library: Library) -> Self {
        let (layout, moved) = match library.kind {
            LibraryKind::Folder => (LibraryLayout::Folder, photo.moved_batch_id.is_some()),
            LibraryKind::ApplePhotos => (LibraryLayout::Photos, false),
        };
        Self {
            data: laravel::config().section::<DataDir>().clone(),
            library_id: library.id,
            library: library.path.into(),
            layout,
            rel_path: photo.rel_path.into(),
            content_hash: photo.content_hash,
            moved,
        }
    }

    fn thumbnail(&self) -> Result<Option<Image>, Unavailable> {
        Ok(self.cached(Cached::Thumbnail).ok())
    }

    fn full(&self) -> Result<Option<Image>, Unavailable> {
        let opened = self.open_photo()?;
        let content_type = match opened.format {
            Format::Jpeg => "image/jpeg",
            Format::Png => "image/png",
            Format::Webp => "image/webp",
            Format::Heic => return Ok(self.cached(Cached::Converted).ok()),
        };
        let metadata = opened.file.metadata()?;
        let modified = metadata.modified()?.duration_since(UNIX_EPOCH);
        let version = format!("{}-{}", metadata.len(), modified.map_or(0, |since| since.as_nanos()));
        Ok(Some(Image {
            file: opened.file,
            content_type,
            version,
        }))
    }

    fn cached(&self, copy: Cached) -> Result<Image, Unavailable> {
        // Parsed, so that nothing stored can name another file.
        let hash: ContentHash = self.content_hash.parse()?;
        let name = match copy {
            Cached::Thumbnail => format!("{hash}.jpg"),
            Cached::Converted => format!("{hash}.converted.jpg"),
        };
        let root = fs::canonicalize(self.data.root())?;
        let folder = self.data.thumbs(self.library_id);
        let folder = folder.strip_prefix(self.data.root()).map_err(io::Error::other)?;
        Ok(Image {
            file: serve::jpeg(&root, &folder.join(&name))?,
            content_type: "image/jpeg",
            version: name,
        })
    }

    /// Makes what is missing in the cache, from the photo as it was analysed. The library is only read.
    fn restore(&self) -> Result<(), Unavailable> {
        let hash: ContentHash = self.content_hash.parse()?;
        let opened = self.open_photo()?;
        let mut cache = ThumbCache::open(&self.data.thumbs(self.library_id), &self.library)?;
        if let Some(sips) = Sips::find() {
            cache = cache.with_converter(Arc::new(sips));
        }
        cache.restore(opened.file, &self.rel_path, hash, &Options::default())?;
        Ok(())
    }

    fn open_photo(&self) -> Result<serve::Opened, Unavailable> {
        // Something else may be at the old place by now.
        if self.moved {
            return Err(Unavailable::Moved);
        }
        Ok(serve::photo(self.layout, &self.library, Path::new(&self.rel_path))?)
    }
}

fn shown(found: Result<Option<Image>, Unavailable>) -> Option<Image> {
    found
        .inspect_err(|error| match error {
            Unavailable::Moved => {}
            Unavailable::File(error) if error.kind() == ErrorKind::NotFound => {}
            error => tracing::warn!(%error, "not showing a photo"),
        })
        .ok()
        .flatten()
}
