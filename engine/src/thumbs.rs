//! Cached JPEG thumbnails, keyed by content hash (PRD F11).
//!
//! Thumbnails are upright, at most [`THUMB_EDGE`] pixels long, and carry no EXIF data (so no location); only
//! an RGB colour profile is kept. A [`ThumbCache`] refuses to live inside the library it serves or inside a
//! Photos library.
//!
//! Set [`Options::thumbnails`](crate::analyze::Options::thumbnails) to make them while analysing, from the same
//! decode; [`ThumbCache::thumbnail`] makes any that are missing. Writes are atomic and safe to run in
//! parallel.

use std::fs::{self, File};
use std::io::{self, ErrorKind, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use image::codecs::jpeg::JpegEncoder;
use image::{DynamicImage, ImageEncoder, ImageError, Rgb, RgbImage};

use crate::analyze::{self, AnalyzeError, Decoded, Options, Photo};
use crate::convert::Converter;
use crate::hash::ContentHash;
use crate::paths;
use crate::scan::is_photos_library;
use crate::time::unix_nanos;

/// Longest edge of a thumbnail, in pixels. Smaller photos keep their size.
pub const THUMB_EDGE: u32 = 400;

const QUALITY: u8 = 82;

/// A directory of thumbnails (and of JPEG copies of HEIC photos) for one library.
#[derive(Debug, Clone)]
pub struct ThumbCache {
    dir: PathBuf,
    converter: Option<Arc<dyn Converter>>,
}

/// Why a cache could not be opened.
#[derive(Debug, thiserror::Error)]
pub enum CacheError {
    #[error("will not cache thumbnails in {path}: {reason}")]
    Forbidden { path: PathBuf, reason: &'static str },
    #[error("cannot use {path}: {source}")]
    Io { path: PathBuf, source: io::Error },
}

/// Why one thumbnail could not be made.
#[derive(Debug, thiserror::Error)]
pub enum ThumbError {
    /// The photo could not be read or decoded.
    #[error(transparent)]
    Photo(#[from] AnalyzeError),
    #[error("{0} has changed since it was analysed")]
    Changed(PathBuf),
    #[error("cannot encode a thumbnail for {path}: {source}")]
    Encode { path: PathBuf, source: ImageError },
    #[error("cannot write {path}: {source}")]
    Write { path: PathBuf, source: io::Error },
}

impl ThumbCache {
    /// Opens `dir`, creating it if needed. `library` is the root of the library whose photos will be cached; it
    /// must exist. Nothing is created if `dir` is refused.
    pub fn open(dir: &Path, library: &Path) -> Result<Self, CacheError> {
        let dir = check(dir, library)?;
        fs::create_dir_all(&dir).map_err(cache_io(&dir))?;
        // Again, now that all of it exists.
        let dir = check(&dir, library)?;
        Ok(Self { dir, converter: None })
    }

    /// Enables HEIC photos, which are converted to a JPEG in this cache (see [`crate::convert`]).
    #[must_use]
    pub fn with_converter(mut self, converter: Arc<dyn Converter>) -> Self {
        self.converter = Some(converter);
        self
    }

    /// The directory, with symlinks resolved.
    pub fn dir(&self) -> &Path {
        &self.dir
    }

    /// Where the thumbnail of this content is or will be.
    pub fn path(&self, hash: ContentHash) -> PathBuf {
        self.dir.join(format!("{hash}.jpg"))
    }

    /// The thumbnail, if it has been made.
    pub fn get(&self, hash: ContentHash) -> Option<PathBuf> {
        Some(self.path(hash)).filter(|path| is_complete_jpeg(path))
    }

    /// The full-size JPEG copy of a HEIC photo, if one has been made. Unlike a thumbnail it keeps its EXIF data.
    pub fn converted(&self, hash: ContentHash) -> Option<PathBuf> {
        Some(self.converted_path(hash)).filter(|path| is_complete_jpeg(path))
    }

    /// Returns the thumbnail of `photo`, making it first if needed. `hash` is the photo's
    /// [`Analysis::content_hash`](crate::analyze::Analysis::content_hash); an existing thumbnail is returned
    /// without reading the photo. Only the limits in `options` are used.
    pub fn thumbnail(&self, photo: &Path, hash: ContentHash, options: &Options) -> Result<PathBuf, ThumbError> {
        if let Some(existing) = self.get(hash) {
            return Ok(existing);
        }
        analyze::contain_panic(photo, || {
            let read = Photo::read(photo, options)?;
            if read.content_hash != hash {
                return Err(ThumbError::Changed(photo.to_path_buf()));
            }
            let decoded = read.decode(photo, options, Some(self))?;
            self.store(hash, &decoded)?;
            Ok(self.path(hash))
        })
    }

    /// Makes whatever is missing of the thumbnail and, for a HEIC photo, of its JPEG copy, reading nothing but
    /// `source`: a file the caller has opened and checked (see [`crate::serve`]). `name` is used in errors and
    /// is not opened. Fails if `source` does not hold the content `hash` stands for.
    pub fn restore(&self, source: File, name: &Path, hash: ContentHash, options: &Options) -> Result<(), ThumbError> {
        analyze::contain_panic(name, || {
            let read = Photo::read_open(source, name, options)?;
            if read.content_hash != hash {
                return Err(ThumbError::Changed(name.to_path_buf()));
            }
            if let Some(bytes) = read.heic()
                && self.converted(hash).is_none()
            {
                self.convert_copy(bytes, name, hash)?;
            }
            if self.get(hash).is_none() {
                let decoded = read.decode(name, options, Some(self))?;
                self.store(hash, &decoded)?;
            }
            Ok(())
        })
    }

    /// Converts a private copy of `bytes`: a converter takes a path, and the original's may lead elsewhere by
    /// the time it is opened.
    fn convert_copy(&self, bytes: &[u8], name: &Path, hash: ContentHash) -> Result<(), ThumbError> {
        let copy = self.temporary("heic");
        let write_failed = |source| ThumbError::Write {
            path: copy.clone(),
            source,
        };
        let written = File::options()
            .write(true)
            .create_new(true)
            .open(&copy)
            .and_then(|mut file| file.write_all(bytes));
        let outcome = written.map_err(write_failed).and_then(|()| {
            let converted = self
                .convert(&copy, hash)
                .ok_or_else(|| AnalyzeError::Unsupported(name.to_path_buf()))?;
            converted.map(drop).map_err(|source| {
                ThumbError::Photo(AnalyzeError::Convert {
                    path: name.to_path_buf(),
                    source,
                })
            })
        });
        // Only ever our own copy; there may be none.
        let _ = fs::remove_file(&copy);
        outcome
    }

    /// Makes and stores the thumbnail of an already decoded photo.
    pub(crate) fn store(&self, hash: ContentHash, decoded: &Decoded) -> Result<(), ThumbError> {
        let target = self.path(hash);
        let bytes = render(decoded).map_err(|source| ThumbError::Encode {
            path: target.clone(),
            source,
        })?;
        self.publish(&target, |temp| {
            File::options()
                .write(true)
                .create_new(true)
                .open(temp)?
                .write_all(&bytes)
        })
        .map_err(|source| ThumbError::Write { path: target, source })
    }

    /// The JPEG copy of a HEIC photo, converting it first if needed. `None` without a converter.
    pub(crate) fn convert(&self, photo: &Path, hash: ContentHash) -> Option<io::Result<PathBuf>> {
        if let Some(existing) = self.converted(hash) {
            return Some(Ok(existing));
        }
        let converter = self.converter.as_ref()?;
        let target = self.converted_path(hash);
        let outcome = self.publish(&target, |temp| {
            converter.convert_to_jpeg(photo, temp)?;
            if is_complete_jpeg(temp) {
                Ok(())
            } else {
                Err(io::Error::other("the converter did not produce a complete JPEG"))
            }
        });
        Some(outcome.map(|()| target))
    }

    fn converted_path(&self, hash: ContentHash) -> PathBuf {
        self.dir.join(format!("{hash}.converted.jpg"))
    }

    /// Lets `fill` create a temporary file, then renames it to `target`, so that `target` is never seen half
    /// written. Not synced to disk: a copy cut short by a crash fails [`is_complete_jpeg`] and is made again.
    fn publish(&self, target: &Path, fill: impl FnOnce(&Path) -> io::Result<()>) -> io::Result<()> {
        let temp = self.temporary("jpg");
        let outcome = fill(&temp).and_then(|()| fs::rename(&temp, target));
        if outcome.is_err() {
            // Only ever our own temporary file; there may be none.
            let _ = fs::remove_file(&temp);
        }
        outcome
    }
}

impl ThumbCache {
    /// A name in the cache that nothing else uses.
    fn temporary(&self, extension: &str) -> PathBuf {
        static COUNTER: AtomicU64 = AtomicU64::new(0);
        self.dir.join(format!(
            ".tmp-{}-{}-{}.{extension}",
            std::process::id(),
            unix_nanos(std::time::SystemTime::now()),
            COUNTER.fetch_add(1, Ordering::Relaxed),
        ))
    }
}

/// A regular file (not a link to one) that starts and ends like a JPEG.
fn is_complete_jpeg(path: &Path) -> bool {
    let ends = || -> io::Result<bool> {
        let metadata = fs::symlink_metadata(path)?;
        if !metadata.is_file() {
            return Ok(false);
        }
        has_jpeg_ends(&mut File::open(path)?)
    };
    ends().unwrap_or(false)
}

/// Whether the file starts and ends like a JPEG. Leaves it rewound.
pub(crate) fn has_jpeg_ends(file: &mut File) -> io::Result<bool> {
    if file.metadata()?.len() < 4 {
        return Ok(false);
    }
    let (mut start, mut end) = ([0; 2], [0; 2]);
    file.rewind()?;
    file.read_exact(&mut start)?;
    file.seek(SeekFrom::End(-2))?;
    file.read_exact(&mut end)?;
    file.rewind()?;
    Ok(start == [0xFF, 0xD8] && end == [0xFF, 0xD9])
}

fn render(decoded: &Decoded) -> Result<Vec<u8>, ImageError> {
    // JPEG has no transparency: lay the picture on white before scaling, so hidden colours do not bleed.
    let flattened = decoded
        .pixels
        .color()
        .has_alpha()
        .then(|| DynamicImage::ImageRgb8(on_white(&decoded.pixels)));
    let pixels = flattened.as_ref().unwrap_or(&decoded.pixels);

    let mut small = if pixels.width().max(pixels.height()) > THUMB_EDGE {
        DynamicImage::ImageRgb8(pixels.thumbnail(THUMB_EDGE, THUMB_EDGE).into_rgb8())
    } else {
        DynamicImage::ImageRgb8(pixels.to_rgb8())
    };
    // Turned after scaling, which is far cheaper; the bounding box is square, so the size is the same.
    small.apply_orientation(decoded.meta.orientation);

    let mut bytes = Vec::new();
    let mut encoder = JpegEncoder::new_with_quality(&mut bytes, QUALITY);
    // A gray or CMYK profile would not describe RGB pixels.
    if let Some(profile) = decoded.icc_profile.as_ref().filter(|p| p.get(16..20) == Some(b"RGB ")) {
        encoder
            .set_icc_profile(profile.clone())
            .map_err(ImageError::Unsupported)?;
    }
    small.write_with_encoder(encoder)?;
    Ok(bytes)
}

fn on_white(image: &DynamicImage) -> RgbImage {
    // Not copied if it is RGBA already: these are full-size pixels.
    let owned;
    let rgba = match image.as_rgba8() {
        Some(rgba) => rgba,
        None => {
            owned = image.to_rgba8();
            &owned
        }
    };
    RgbImage::from_fn(rgba.width(), rgba.height(), |x, y| {
        let [r, g, b, alpha] = rgba.get_pixel(x, y).0;
        let blend = |level: u8| {
            let (level, alpha) = (u32::from(level), u32::from(alpha));
            // At most 255.
            ((level * alpha + 255 * (255 - alpha) + 127) / 255) as u8
        };
        Rgb([blend(r), blend(g), blend(b)])
    })
}

fn cache_io(path: &Path) -> impl FnOnce(io::Error) -> CacheError {
    let path = path.to_path_buf();
    move |source| CacheError::Io { path, source }
}

/// The physical location of `dir`, or an error if no cache may be there.
fn check(dir: &Path, library: &Path) -> Result<PathBuf, CacheError> {
    let resolved = paths::resolve(dir).map_err(|(at, source)| cache_io(&at)(source))?;
    let forbidden = |reason| CacheError::Forbidden {
        path: resolved.clone(),
        reason,
    };
    if resolved.iter().any(is_photos_library) {
        return Err(forbidden("it is inside a Photos library"));
    }
    let library_id = identity(library).map_err(cache_io(library))?;
    // Compares the folders themselves, so no spelling of the library's path gets past.
    for ancestor in resolved.ancestors() {
        match identity(ancestor) {
            Ok(id) if id == library_id => return Err(forbidden("it is inside the photo library")),
            Ok(_) => {}
            Err(error) if error.kind() == ErrorKind::NotFound => {}
            Err(error) => return Err(cache_io(ancestor)(error)),
        }
    }
    Ok(resolved)
}

/// What tells one folder apart from another, whatever path leads to it.
#[cfg(unix)]
fn identity(path: &Path) -> io::Result<(u64, u64)> {
    use std::os::unix::fs::MetadataExt;
    fs::metadata(path).map(|m| (m.dev(), m.ino()))
}

#[cfg(not(unix))]
fn identity(path: &Path) -> io::Result<PathBuf> {
    fs::canonicalize(path)
}
