//! Decodes photos and measures them: fingerprints (PRD F4), sharpness and exposure (PRD F5). Photos are only
//! read; with [`Options::thumbnails`] set, thumbnails are written to that cache from the same decode.
//!
//! Everything is measured on a grayscale copy whose longest edge is [`ANALYSIS_EDGE`] pixels, turned upright.
//! Smaller photos are scaled *up* to it: at their own size they pack more edges into each pixel, so a thumbnail
//! sized copy would look sharper than its original and be picked as the best of its group.
//!
//! An [`Analysis`] is plain data: store it, and grouping or regrouping never needs the file again. On a
//! re-scan, skip files whose [`FileEntry::stamp`](crate::scan::FileEntry::stamp) equals the stored
//! [`Analysis::stamp`].

use std::fs::{self, File};
use std::io::{self, Cursor, Read};
use std::panic::{self, AssertUnwindSafe};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, PoisonError};
use std::time::SystemTime;

use image::imageops::FilterType;
use image::{DynamicImage, GrayImage, ImageDecoder, ImageError, ImageReader, Limits};
use rayon::prelude::*;
use serde::{Deserialize, Serialize};

use crate::convert;
use crate::hash::{ContentHash, PerceptualHash, Signature};
use crate::meta::{Header, PhotoMeta, TimeSource};
use crate::scan::FileStamp;
use crate::thumbs::{ThumbCache, ThumbError};
use crate::time::unix_nanos;

/// Longest edge, in pixels, of the image that is measured.
pub const ANALYSIS_EDGE: u32 = 512;

/// No side of a photo may be longer: the JPEG maximum.
const MAX_EDGE: u32 = 65_535;
/// Each worker may hold a whole decoded photo, so more of them mostly costs memory.
const MAX_DEFAULT_WORKERS: usize = 8;

/// Limits on resources. The defaults suit photos up to 200 megapixels.
#[derive(Debug, Clone)]
pub struct Options {
    /// Photos decoded at the same time by [`analyze_batch`]; 0 means one per CPU core, at most 8. Memory use
    /// grows with this: allow about 8 bytes per pixel per worker (400 MB for a 48 megapixel photo).
    pub workers: usize,
    /// Photos claiming more pixels are refused before they are decoded.
    pub max_pixels: u64,
    /// Larger files are refused without being read.
    pub max_file_bytes: u64,
    /// Where to write each analysed photo's thumbnail, if it is not there yet. Open the cache for the library
    /// being analysed. HEIC photos can only be read if this cache has a converter.
    pub thumbnails: Option<ThumbCache>,
}

impl Default for Options {
    fn default() -> Self {
        Self {
            workers: 0,
            max_pixels: 250_000_000,
            max_file_bytes: 512 * 1024 * 1024,
            thumbnails: None,
        }
    }
}

/// Everything later stages need to know about one photo.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Analysis {
    /// Size and mtime of the file as it was read.
    pub stamp: FileStamp,
    pub content_hash: ContentHash,
    /// Milliseconds since the Unix epoch: EXIF date, else mtime (see [`crate::meta`]).
    pub captured_at_ms: i64,
    pub time_source: TimeSource,
    /// Width as displayed (EXIF orientation applied).
    pub width: u32,
    /// Height as displayed.
    pub height: u32,
    pub phash: PerceptualHash,
    /// A closer look than `phash`, for telling copies apart from similar photos.
    pub signature: Signature,
    /// Variance of the Laplacian; higher is sharper. Only comparable between pictures of the same scene.
    /// Zero if the measured image is less than 3 pixels wide or high.
    pub sharpness: f64,
    /// Share of pixels that are clipped (darker than 5 or brighter than 250), from 0.0 to 1.0.
    pub exposure_penalty: f64,
}

/// Why one photo could not be analysed.
#[derive(Debug, thiserror::Error)]
pub enum AnalyzeError {
    #[error("cannot read {path}: {source}")]
    Io { path: PathBuf, source: io::Error },
    #[error("{0} is not a regular file")]
    NotAFile(PathBuf),
    #[error("{path} is not a readable image: {source}")]
    Image { path: PathBuf, source: ImageError },
    #[error("{path} is too large to analyse: {reason}")]
    TooLarge { path: PathBuf, reason: String },
    /// A HEIC photo and no converter (PRD S1).
    #[error("{0} is a HEIC photo, which cannot be read on this system")]
    Unsupported(PathBuf),
    #[error("cannot convert {path} to JPEG: {source}")]
    Convert { path: PathBuf, source: io::Error },
    /// A bug in a decoder, contained so that the other photos are still analysed.
    #[error("analysing {0} crashed")]
    Panicked(PathBuf),
}

impl AnalyzeError {
    /// The photo concerned.
    pub fn path(&self) -> &Path {
        match self {
            Self::Io { path, .. }
            | Self::Image { path, .. }
            | Self::TooLarge { path, .. }
            | Self::Convert { path, .. } => path,
            Self::NotAFile(path) | Self::Unsupported(path) | Self::Panicked(path) => path,
        }
    }
}

/// Why a batch could not be started.
#[derive(Debug, thiserror::Error)]
pub enum BatchError {
    #[error("cannot start analysis threads: {0}")]
    Threads(#[from] rayon::ThreadPoolBuildError),
}

/// Reported by [`analyze_batch`] after each photo.
#[derive(Debug)]
pub struct Progress<'a> {
    /// Photos finished so far, this one included.
    pub done: usize,
    pub total: usize,
    /// Position of this photo in the input.
    pub index: usize,
    pub outcome: &'a Result<Analysis, AnalyzeError>,
    /// Why the photo was analysed but its thumbnail not stored. [`ThumbCache::thumbnail`] can try again.
    pub thumbnail_error: Option<&'a ThumbError>,
}

/// Analyses one photo. The format is taken from the content, not the file name.
pub fn analyze_file(path: &Path, options: &Options) -> Result<Analysis, AnalyzeError> {
    contain_panic(path, || measure(path, options)).map(|(analysis, _)| analysis)
}

/// Analyses many photos in parallel. The outcomes are in the order of `paths`; one failing does not affect
/// the others.
///
/// `on_progress` is called once per photo as it finishes, in no particular order of `index`, but never
/// concurrently and with `done` counting up. It runs on a worker thread and holds up the others while it
/// runs. Blocks until all are done: call it off any async executor.
pub fn analyze_batch<P: AsRef<Path> + Sync>(
    paths: &[P],
    options: &Options,
    on_progress: impl FnMut(Progress<'_>) + Send,
) -> Result<Vec<Result<Analysis, AnalyzeError>>, BatchError> {
    let workers = match options.workers {
        0 => std::thread::available_parallelism().map_or(1, |n| n.get().min(MAX_DEFAULT_WORKERS)),
        n => n,
    };
    let pool = rayon::ThreadPoolBuilder::new().num_threads(workers).build()?;
    let total = paths.len();
    let report = Mutex::new((0, on_progress));
    Ok(pool.install(|| {
        paths
            .par_iter()
            .enumerate()
            // Photos are big units of work: hand them out one by one.
            .with_max_len(1)
            .map(|(index, path)| {
                let path = path.as_ref();
                let (outcome, thumbnail_error) = match contain_panic(path, || measure(path, options)) {
                    Ok((analysis, thumbnail_error)) => (Ok(analysis), thumbnail_error),
                    Err(error) => (Err(error), None),
                };
                let mut guard = report.lock().unwrap_or_else(PoisonError::into_inner);
                let (done, on_progress) = &mut *guard;
                *done += 1;
                on_progress(Progress {
                    done: *done,
                    total,
                    index,
                    outcome: &outcome,
                    thumbnail_error: thumbnail_error.as_ref(),
                });
                drop(guard);
                outcome
            })
            .collect()
    }))
}

pub(crate) fn contain_panic<T, E: From<AnalyzeError>>(
    path: &Path,
    work: impl FnOnce() -> Result<T, E>,
) -> Result<T, E> {
    // Nothing the closure touches is used again after a panic.
    panic::catch_unwind(AssertUnwindSafe(work))
        .unwrap_or_else(|_| Err(AnalyzeError::Panicked(path.to_path_buf()).into()))
}

/// A photo file as it was read.
pub(crate) struct Photo {
    bytes: Vec<u8>,
    pub(crate) stamp: FileStamp,
    modified: SystemTime,
    pub(crate) content_hash: ContentHash,
}

impl Photo {
    pub(crate) fn read(path: &Path, options: &Options) -> Result<Self, AnalyzeError> {
        Ok(Self::new(read_file(path, options.max_file_bytes)?))
    }

    /// Reads a file the caller has opened; `path` only names it in errors.
    pub(crate) fn read_open(file: File, path: &Path, options: &Options) -> Result<Self, AnalyzeError> {
        Ok(Self::new(read_opened(file, path, options.max_file_bytes)?))
    }

    fn new((bytes, stamp, modified): (Vec<u8>, FileStamp, SystemTime)) -> Self {
        let content_hash = ContentHash::of(&bytes);
        Self {
            bytes,
            stamp,
            modified,
            content_hash,
        }
    }

    /// The file's bytes if they are a HEIC photo.
    pub(crate) fn heic(&self) -> Option<&[u8]> {
        Some(self.bytes.as_slice()).filter(|bytes| convert::is_heif(bytes))
    }

    /// Decodes the pixels, going through a JPEG in `cache` for HEIC. Capture time is always the original's.
    pub(crate) fn decode(
        self,
        path: &Path,
        options: &Options,
        cache: Option<&ThumbCache>,
    ) -> Result<Decoded, AnalyzeError> {
        let mut header = Header::read(&mut Cursor::new(self.bytes.as_slice()));
        let bytes = if convert::is_heif(&self.bytes) {
            let unsupported = || AnalyzeError::Unsupported(path.to_path_buf());
            let converted = cache
                .ok_or_else(unsupported)?
                .convert(path, self.content_hash)
                .ok_or_else(unsupported)?
                .map_err(|source| AnalyzeError::Convert {
                    path: path.to_path_buf(),
                    source,
                })?;
            let (bytes, ..) = read_file(&converted, options.max_file_bytes)?;
            // The converter decides whether the pixels it wrote still need turning.
            header.take_orientation(&Header::read(&mut Cursor::new(bytes.as_slice())));
            bytes
        } else {
            self.bytes
        };

        let mut decoder = open_decoder(path, bytes, options.max_pixels)?;
        let meta = header.describe(self.modified, decoder.dimensions());
        // A broken profile is no reason to refuse the photo.
        let icc_profile = decoder.icc_profile().unwrap_or_default();
        let pixels = DynamicImage::from_decoder(decoder).map_err(|source| image_error(path, source))?;
        Ok(Decoded {
            pixels,
            meta,
            icc_profile,
        })
    }
}

/// The pixels of a photo, as stored: `meta.orientation` is not applied yet.
pub(crate) struct Decoded {
    pub(crate) pixels: DynamicImage,
    pub(crate) meta: PhotoMeta,
    pub(crate) icc_profile: Option<Vec<u8>>,
}

fn measure(path: &Path, options: &Options) -> Result<(Analysis, Option<ThumbError>), AnalyzeError> {
    let photo = Photo::read(path, options)?;
    let (stamp, content_hash) = (photo.stamp, photo.content_hash);
    let cache = options.thumbnails.as_ref();
    let decoded = photo.decode(path, options, cache)?;
    let thumbnail_error = cache
        .filter(|cache| cache.get(content_hash).is_none())
        .and_then(|cache| cache.store(content_hash, &decoded).err());
    let Decoded { pixels, meta, .. } = decoded;

    // Gray first and turn last: both are far cheaper that way round, with the same result.
    let gray = DynamicImage::ImageLuma8(pixels.into_luma8());
    let mut small = gray.resize(ANALYSIS_EDGE, ANALYSIS_EDGE, FilterType::Triangle);
    drop(gray);
    small.apply_orientation(meta.orientation);
    let small = small.into_luma8();

    let analysis = Analysis {
        stamp,
        content_hash,
        captured_at_ms: meta.captured_at_ms,
        time_source: meta.time_source,
        width: meta.width,
        height: meta.height,
        phash: PerceptualHash::of(&small),
        signature: Signature::of(&small),
        sharpness: laplacian_variance(&small),
        exposure_penalty: clipped_share(&small),
    };
    Ok((analysis, thumbnail_error))
}

fn read_file(path: &Path, max_bytes: u64) -> Result<(Vec<u8>, FileStamp, SystemTime), AnalyzeError> {
    let io_error = |source| AnalyzeError::Io {
        path: path.to_path_buf(),
        source,
    };
    // Checked before opening: opening a named pipe would block.
    if !fs::metadata(path).map_err(io_error)?.is_file() {
        return Err(AnalyzeError::NotAFile(path.to_path_buf()));
    }
    read_opened(File::open(path).map_err(io_error)?, path, max_bytes)
}

fn read_opened(file: File, path: &Path, max_bytes: u64) -> Result<(Vec<u8>, FileStamp, SystemTime), AnalyzeError> {
    let io_error = |source| AnalyzeError::Io {
        path: path.to_path_buf(),
        source,
    };
    let too_large = || AnalyzeError::TooLarge {
        path: path.to_path_buf(),
        reason: format!("the file exceeds {max_bytes} bytes"),
    };
    let metadata = file.metadata().map_err(io_error)?;
    let modified = metadata.modified().map_err(io_error)?;
    let size = metadata.len();
    if size > max_bytes {
        return Err(too_large());
    }
    let mut bytes = Vec::with_capacity(usize::try_from(size).map_err(|_| too_large())?);
    // Bounded even if the file grows while it is read.
    file.take(max_bytes.saturating_add(1))
        .read_to_end(&mut bytes)
        .map_err(io_error)?;
    if bytes.len() as u64 > max_bytes {
        return Err(too_large());
    }
    let stamp = FileStamp {
        size,
        mtime_nanos: unix_nanos(modified),
    };
    Ok((bytes, stamp, modified))
}

/// Reads the header and refuses oversized images, so that nothing proportional to the claimed size has been
/// allocated yet.
fn open_decoder(path: &Path, bytes: Vec<u8>, max_pixels: u64) -> Result<impl ImageDecoder, AnalyzeError> {
    // Four bytes per pixel: RGBA.
    let max_decoded = max_pixels.saturating_mul(4);
    let mut limits = Limits::default();
    limits.max_image_width = Some(MAX_EDGE);
    limits.max_image_height = Some(MAX_EDGE);
    limits.max_alloc = Some(max_decoded);

    let mut reader = ImageReader::new(Cursor::new(bytes))
        .with_guessed_format()
        .map_err(|source| AnalyzeError::Io {
            path: path.to_path_buf(),
            source,
        })?;
    reader.limits(limits);
    let decoder = reader.into_decoder().map_err(|source| image_error(path, source))?;

    let (width, height) = decoder.dimensions();
    let too_large = u64::from(width) * u64::from(height) > max_pixels
        || width.max(height) > MAX_EDGE
        || decoder.total_bytes() > max_decoded;
    if too_large {
        return Err(AnalyzeError::TooLarge {
            path: path.to_path_buf(),
            reason: format!("{width}x{height} pixels"),
        });
    }
    Ok(decoder)
}

fn image_error(path: &Path, source: ImageError) -> AnalyzeError {
    let path = path.to_path_buf();
    match source {
        ImageError::Limits(limit) => AnalyzeError::TooLarge {
            path,
            reason: limit.to_string(),
        },
        source => AnalyzeError::Image { path, source },
    }
}

/// Variance of the 4-neighbour Laplacian over all pixels that have four neighbours.
fn laplacian_variance(image: &GrayImage) -> f64 {
    let (width, height) = (image.width() as usize, image.height() as usize);
    if width < 3 || height < 3 {
        return 0.0;
    }
    let pixels = image.as_raw();
    let at = |x: usize, y: usize| i64::from(pixels[y * width + x]);
    // Integers keep the sums exact: at most 512 x 512 values of at most 1020.
    let (mut sum, mut squares) = (0i64, 0i64);
    for y in 1..height - 1 {
        for x in 1..width - 1 {
            let value = at(x - 1, y) + at(x + 1, y) + at(x, y - 1) + at(x, y + 1) - 4 * at(x, y);
            sum += value;
            squares += value * value;
        }
    }
    let count = ((width - 2) * (height - 2)) as f64;
    let mean = sum as f64 / count;
    squares as f64 / count - mean * mean
}

fn clipped_share(image: &GrayImage) -> f64 {
    let pixels = image.as_raw();
    let clipped = pixels.iter().filter(|&&level| !(5..=250).contains(&level)).count();
    clipped as f64 / pixels.len().max(1) as f64
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_panic_becomes_a_result_for_that_photo() {
        let outcome: Result<(), AnalyzeError> = contain_panic(Path::new("a.jpg"), || panic!("decoder bug"));
        assert!(matches!(outcome, Err(AnalyzeError::Panicked(path)) if path == Path::new("a.jpg")));
    }

    #[test]
    fn laplacian_variance_of_a_single_bright_pixel() {
        let mut image = GrayImage::new(5, 5);
        image.put_pixel(2, 2, image::Luma([10]));
        // Nine responses: -40 at the centre, 10 at its four neighbours, 0 elsewhere; mean 0.
        assert_eq!(laplacian_variance(&image), 2000.0 / 9.0);
    }
}
