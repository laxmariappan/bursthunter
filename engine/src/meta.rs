//! Capture time and dimensions of a photo (PRD F3), read from headers only.
//!
//! Every capture time is an absolute instant, in milliseconds since the Unix epoch, so EXIF dates, file
//! mtimes and the Apple Photos database compare directly. EXIF usually stores wall-clock time without a
//! zone: unless `OffsetTimeOriginal` is present, it is read in this machine's local time zone.

use std::fs::File;
use std::io::{self, BufReader, Seek};
use std::path::{Path, PathBuf};

use image::{ImageDecoder, ImageError, ImageReader};
use jiff::tz::{Offset, TimeZone};

use crate::time::unix_nanos;

pub use image::metadata::Orientation;

/// What [`read`] learned about a photo.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PhotoMeta {
    /// Milliseconds since the Unix epoch.
    pub captured_at_ms: i64,
    pub time_source: TimeSource,
    /// Width as displayed, that is after applying `orientation`.
    pub width: u32,
    /// Height as displayed.
    pub height: u32,
    /// To be applied to the decoded pixels, with `DynamicImage::apply_orientation`.
    pub orientation: Orientation,
}

/// Where a capture time came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(
    feature = "fixtures",
    derive(serde::Serialize, serde::Deserialize),
    serde(rename_all = "snake_case")
)]
pub enum TimeSource {
    /// EXIF `DateTimeOriginal`.
    Exif,
    /// File modification time.
    Mtime,
}

/// Why a photo could not be read.
#[derive(Debug, thiserror::Error)]
pub enum MetaError {
    #[error("cannot read {path}: {source}")]
    Io { path: PathBuf, source: io::Error },
    #[error("{path} is not a readable image: {source}")]
    Image { path: PathBuf, source: ImageError },
}

/// Reads capture time, dimensions and orientation without decoding the pixels.
///
/// The format is taken from the content, not the file name. A missing or unusable EXIF block or date is not
/// an error: the modification time is used instead.
pub fn read(path: &Path) -> Result<PhotoMeta, MetaError> {
    let io_error = |source| MetaError::Io {
        path: path.to_path_buf(),
        source,
    };
    let image_error = |source| MetaError::Image {
        path: path.to_path_buf(),
        source,
    };

    let file = File::open(path).map_err(io_error)?;
    let modified = file.metadata().and_then(|m| m.modified()).map_err(io_error)?;
    let mut reader = BufReader::new(file);

    let (width, height) = ImageReader::new(&mut reader)
        .with_guessed_format()
        .map_err(io_error)?
        .into_decoder()
        .map_err(image_error)?
        .dimensions();

    reader.rewind().map_err(io_error)?;
    let exif = exif::Reader::new()
        .continue_on_error(true)
        .read_from_container(&mut reader)
        .or_else(|error| error.distill_partial_result(|_| {}))
        .ok();

    let orientation = exif.as_ref().and_then(orientation).unwrap_or(Orientation::NoTransforms);
    let sideways = matches!(
        orientation,
        Orientation::Rotate90 | Orientation::Rotate270 | Orientation::Rotate90FlipH | Orientation::Rotate270FlipH
    );
    let (width, height) = if sideways { (height, width) } else { (width, height) };

    let (captured_at_ms, time_source) = match exif.as_ref().and_then(|e| exif_time(e, &TimeZone::system())) {
        Some(taken) => (taken, TimeSource::Exif),
        None => (unix_nanos(modified).div_euclid(1_000_000), TimeSource::Mtime),
    };

    Ok(PhotoMeta {
        captured_at_ms,
        time_source,
        width,
        height,
        orientation,
    })
}

fn orientation(exif: &exif::Exif) -> Option<Orientation> {
    let value = exif
        .get_field(exif::Tag::Orientation, exif::In::PRIMARY)?
        .value
        .get_uint(0)?;
    Orientation::from_exif(u8::try_from(value).ok()?)
}

fn exif_time(exif: &exif::Exif, local: &TimeZone) -> Option<i64> {
    let ascii = |tag| match &exif.get_field(tag, exif::In::PRIMARY)?.value {
        exif::Value::Ascii(parts) => parts.first().map(Vec::as_slice),
        _ => None,
    };
    capture_ms(
        ascii(exif::Tag::DateTimeOriginal)?,
        ascii(exif::Tag::SubSecTimeOriginal),
        ascii(exif::Tag::OffsetTimeOriginal),
        local,
    )
}

/// `None` if `taken` is blank, zeroed or not a real date. Bad sub-seconds or offsets are just ignored.
fn capture_ms(taken: &[u8], subsec: Option<&[u8]>, offset: Option<&[u8]>, local: &TimeZone) -> Option<i64> {
    let mut parsed = exif::DateTime::from_ascii(taken).ok()?;
    if let Some(subsec) = subsec {
        let _ = parsed.parse_subsec(subsec);
    }
    if let Some(offset) = offset {
        let _ = parsed.parse_offset(offset);
    }
    // No digital photo predates this: such a year is a placeholder.
    if parsed.year < 1900 {
        return None;
    }
    let wall_clock = jiff::civil::DateTime::new(
        i16::try_from(parsed.year).ok()?,
        i8::try_from(parsed.month).ok()?,
        i8::try_from(parsed.day).ok()?,
        i8::try_from(parsed.hour).ok()?,
        i8::try_from(parsed.minute).ok()?,
        i8::try_from(parsed.second).ok()?,
        i32::try_from(parsed.nanosecond.unwrap_or(0)).ok()?,
    )
    .ok()?;
    let zone = parsed
        .offset
        .filter(|minutes| minutes.unsigned_abs() <= 18 * 60)
        .and_then(|minutes| Offset::from_seconds(i32::from(minutes) * 60).ok())
        .map_or_else(|| local.clone(), TimeZone::fixed);
    // A time skipped or repeated by a daylight-saving change is resolved the way calendar apps do (RFC 5545).
    Some(wall_clock.to_zoned_datetime(zone).ok()?.timestamp().as_millisecond())
}

#[cfg(test)]
mod tests {
    use super::*;

    const TAKEN: &[u8] = b"2026:03:14 10:00:05";
    /// 2026-03-14T10:00:05Z
    const AT_UTC: i64 = 1_773_482_405_000;
    const HOUR: i64 = 3_600_000;

    fn zone(posix: &str) -> TimeZone {
        TimeZone::posix(posix).unwrap()
    }

    #[test]
    fn a_naive_time_is_read_in_the_local_zone() {
        assert_eq!(capture_ms(TAKEN, None, None, &TimeZone::UTC), Some(AT_UTC));
        assert_eq!(
            capture_ms(TAKEN, None, None, &zone("IST-5:30")),
            Some(AT_UTC - 5 * HOUR - HOUR / 2)
        );
    }

    #[test]
    fn an_offset_overrides_the_local_zone() {
        let local = zone("IST-5:30");
        assert_eq!(capture_ms(TAKEN, None, Some(b"+00:00"), &local), Some(AT_UTC));
        assert_eq!(
            capture_ms(TAKEN, None, Some(b"-07:00"), &local),
            Some(AT_UTC + 7 * HOUR)
        );
    }

    #[test]
    fn a_bad_offset_is_ignored() {
        for offset in [&b"      "[..], b"   :  ", b"+99:00", b"05:30", b"Z", b"+ab:cd", b""] {
            assert_eq!(
                capture_ms(TAKEN, None, Some(offset), &TimeZone::UTC),
                Some(AT_UTC),
                "{offset:?}"
            );
        }
    }

    #[test]
    fn subseconds_are_a_decimal_fraction() {
        let cases: [(&[u8], i64); 7] = [
            (b"5", 500),
            (b"05", 50),
            (b"123456", 123),
            (b"7  ", 700),
            (b"   ", 0),
            (b"x1", 0),
            (b"", 0),
        ];
        for (subsec, millis) in cases {
            assert_eq!(
                capture_ms(TAKEN, Some(subsec), None, &TimeZone::UTC),
                Some(AT_UTC + millis),
                "{subsec:?}"
            );
        }
    }

    #[test]
    fn daylight_saving_changes_do_not_lose_photos() {
        let eastern = zone("EST5EDT,M3.2.0,M11.1.0");
        // 02:30 was skipped on 2026-03-08: read as 03:30 EDT.
        assert_eq!(
            capture_ms(b"2026:03:08 02:30:00", None, None, &eastern),
            Some(1_772_955_000_000)
        );
        // 01:30 happened twice on 2026-11-01: the first one (EDT).
        assert_eq!(
            capture_ms(b"2026:11:01 01:30:00", None, None, &eastern),
            Some(1_793_511_000_000)
        );
    }
}
