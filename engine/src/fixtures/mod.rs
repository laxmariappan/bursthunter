//! Deterministic test photos plus `expected.json`, the ground truth for grouping and picking.
//!
//! Needs the `fixtures` feature. See [`generate`].

mod destination;
mod render;

use std::io::Cursor;
use std::path::{Path, PathBuf};
use std::time::{Duration, UNIX_EPOCH};

use image::codecs::jpeg::JpegEncoder;
use image::imageops::{self, FilterType};
use image::{ImageFormat, RgbImage};
use rayon::prelude::*;
use serde::{Deserialize, Serialize};

use destination::{Destination, io};

/// Name of the ground-truth file written at the fixture root.
pub const EXPECTED_FILE: &str = "expected.json";

const SEED: u64 = 0x0b02_5710_2026_0001;
const DAY_MS: i64 = 86_400_000;
/// 2026-03-14T00:00:00Z. EXIF-timed photos are all taken on this day.
const EXIF_DAY_MS: i64 = 1_773_446_400_000;
const EXIF_DATE: &str = "2026:03:14";
/// 2026-06-01T00:00:00Z. The mtime of EXIF-timed files: hours apart, so reading mtime instead finds no bursts.
const DECOY_MTIME_MS: i64 = 1_780_272_000_000;

/// Why fixtures could not be generated or read.
#[derive(Debug, thiserror::Error)]
pub enum FixtureError {
    #[error("refusing to write to {path}: {reason}")]
    ForbiddenDestination { path: PathBuf, reason: &'static str },
    #[error("{0} is not empty and was not created by this generator")]
    NotOurDirectory(PathBuf),
    #[error("{0} already exists with other content; delete the fixture directory and run again")]
    WouldOverwrite(PathBuf),
    #[error("{path}: {source}")]
    Io { path: PathBuf, source: std::io::Error },
    #[error("encoding an image: {0}")]
    Image(#[from] image::ImageError),
    #[error("writing EXIF: {0}")]
    Exif(#[from] exif::Error),
    #[error("{EXPECTED_FILE}: {0}")]
    Json(#[from] serde_json::Error),
}

/// Content of `expected.json`. All paths are relative to the fixture root and use `/`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Expected {
    pub burst_gap_secs: u32,
    pub similar_threshold: u32,
    pub duplicate_threshold: u32,
    /// Every photo, sorted by `rel_path`.
    pub files: Vec<ExpectedFile>,
    pub groups: Vec<ExpectedGroup>,
    /// Photos that belong to no group.
    pub singles: Vec<String>,
}

impl Expected {
    /// Reads `expected.json` from a generated fixture directory.
    pub fn load(dir: &Path) -> Result<Self, FixtureError> {
        let path = dir.join(EXPECTED_FILE);
        let bytes = std::fs::read(&path).map_err(io(&path))?;
        Ok(serde_json::from_slice(&bytes)?)
    }
}

/// One generated photo.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExpectedFile {
    pub rel_path: String,
    /// Photos of the same scene look alike; different scenes do not.
    pub scene: String,
    /// `sharp`, `blur_sigma_1`..`4`, `normal`, `over_exposed`, `original`, `exact_copy`, `resized` or `single`.
    pub variant: String,
    /// Milliseconds since the Unix epoch.
    pub captured_at_ms: i64,
    pub time_source: TimeSource,
    pub width: u32,
    pub height: u32,
}

/// Where a photo's capture time is stored.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TimeSource {
    /// `DateTimeOriginal` with `SubSecTimeOriginal`, offset `+00:00`. The file mtime is deliberately wrong.
    Exif,
    /// No EXIF; the file mtime is the capture time.
    Mtime,
}

/// A group the engine must find.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExpectedGroup {
    pub name: String,
    pub kind: GroupKind,
    /// The photo to keep. Equal scores are broken by earlier capture time, then smaller `rel_path`.
    pub best: String,
    /// Ordered by capture time.
    pub members: Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GroupKind {
    Burst,
    Duplicate,
}

#[derive(Clone, Copy)]
enum Look {
    Plain,
    Blur(u8),
    OverExposed,
    /// Smaller and more compressed, like a copy sent through a chat app.
    Resized,
}

#[derive(Clone, Copy)]
enum Encoding {
    Jpeg,
    Png,
    WebP,
}

struct Shot {
    rel_path: String,
    scene: u64,
    scene_name: String,
    variant: String,
    look: Look,
    encoding: Encoding,
    captured_at_ms: i64,
    time_source: TimeSource,
}

impl Shot {
    #[allow(clippy::too_many_arguments)]
    fn new(
        rel_path: &str,
        scene: u64,
        scene_name: &str,
        variant: &str,
        look: Look,
        time_source: TimeSource,
        captured_at_ms: i64,
    ) -> Self {
        let encoding = match rel_path.rsplit('.').next() {
            Some("png") => Encoding::Png,
            Some("webp") => Encoding::WebP,
            _ => Encoding::Jpeg,
        };
        Self {
            rel_path: rel_path.to_owned(),
            scene,
            scene_name: scene_name.to_owned(),
            variant: variant.to_owned(),
            look,
            encoding,
            captured_at_ms,
            time_source,
        }
    }
}

/// Time of day on the EXIF day.
const fn exif_at(hour: i64, minute: i64, millis: i64) -> i64 {
    EXIF_DAY_MS + (hour * 3600 + minute * 60) * 1000 + millis
}

/// A time `days` after the EXIF day. At least two days away, so no time zone reading can mix the two.
const fn mtime_at(days: i64, hour: i64, millis: i64) -> i64 {
    EXIF_DAY_MS + days * DAY_MS + hour * 3_600_000 + millis
}

fn burst(letter: &str, scene: u64, time_source: TimeSource, start_ms: i64, sigmas: [u8; 5]) -> Vec<Shot> {
    let name = format!("burst_{letter}");
    sigmas
        .into_iter()
        .zip(1..)
        .map(|(sigma, number)| {
            let (variant, look) = match sigma {
                0 => ("sharp".to_owned(), Look::Plain),
                s => (format!("blur_sigma_{s}"), Look::Blur(s)),
            };
            let rel_path = format!("{name}/{letter}_{number}.jpg");
            let at = start_ms + (number - 1) * 500;
            Shot::new(&rel_path, scene, &name, &variant, look, time_source, at)
        })
        .collect()
}

fn plan() -> (Vec<Shot>, Vec<ExpectedGroup>) {
    use TimeSource::{Exif, Mtime};

    // The sharp frame sits at a different position in each burst, so "keep the first" cannot pass.
    let bursts = [
        burst("a", 1, Exif, exif_at(10, 0, 0), [2, 1, 0, 4, 3]),
        burst("b", 2, Mtime, mtime_at(2, 9, 0), [0, 3, 1, 4, 2]),
        burst("c", 3, Exif, exif_at(10, 0, 7_000), [4, 2, 3, 1, 0]),
    ];
    let exposure = vec![
        Shot::new(
            "exposure/e_1.jpg",
            4,
            "exposure",
            "over_exposed",
            Look::OverExposed,
            Exif,
            exif_at(10, 30, 0),
        ),
        Shot::new(
            "exposure/e_2.jpg",
            4,
            "exposure",
            "normal",
            Look::Plain,
            Exif,
            exif_at(10, 30, 500),
        ),
    ];
    // Days apart: only "duplicates anywhere in the library" can bring these together.
    let duplicates = vec![
        Shot::new(
            "duplicates/d_1_original.jpg",
            5,
            "duplicates",
            "original",
            Look::Plain,
            Mtime,
            mtime_at(6, 8, 0),
        ),
        Shot::new(
            "duplicates/d_2_copy.jpg",
            5,
            "duplicates",
            "exact_copy",
            Look::Plain,
            Mtime,
            mtime_at(9, 8, 0),
        ),
        Shot::new(
            "duplicates/d_3_resized.jpg",
            5,
            "duplicates",
            "resized",
            Look::Resized,
            Mtime,
            mtime_at(13, 8, 0),
        ),
    ];
    let single = |rel_path: &str, number: u64, time_source, at| {
        let name = format!("single_{number}");
        Shot::new(rel_path, 5 + number, &name, "single", Look::Plain, time_source, at)
    };
    let singles = vec![
        // 2.5 s after burst A ends: different content just past the gap.
        single("singles/single_1.jpg", 1, Exif, exif_at(10, 0, 4_500)),
        // 1 s apart: inside the gap, kept apart by their hashes alone.
        single("singles/single_2.png", 2, Mtime, mtime_at(3, 12, 0)),
        single("singles/nested/single_3.webp", 3, Mtime, mtime_at(3, 12, 1_000)),
        single("singles/single_4.jpeg", 4, Mtime, mtime_at(4, 15, 0)),
        single("single_5.JPG", 5, Mtime, mtime_at(5, 17, 0)),
    ];

    let group = |kind, shots: &[Shot], best_variant: &str| ExpectedGroup {
        name: shots.first().map(|s| s.scene_name.clone()).unwrap_or_default(),
        kind,
        best: shots
            .iter()
            .find(|s| s.variant == best_variant)
            .map(|s| s.rel_path.clone())
            .unwrap_or_default(),
        members: shots.iter().map(|s| s.rel_path.clone()).collect(),
    };
    let mut groups: Vec<ExpectedGroup> = bursts.iter().map(|b| group(GroupKind::Burst, b, "sharp")).collect();
    groups.push(group(GroupKind::Burst, &exposure, "normal"));
    groups.push(group(GroupKind::Duplicate, &duplicates, "original"));

    let shots = bursts
        .into_iter()
        .flatten()
        .chain(exposure)
        .chain(duplicates)
        .chain(singles)
        .collect();
    (shots, groups)
}

/// Writes the fixture photos and `expected.json` into `out`.
///
/// Every run produces the same bytes and modification times. `out` must be missing, empty or an earlier
/// output of this function; existing files are never overwritten. Photos libraries and `~/Pictures` are refused.
pub fn generate(out: &Path) -> Result<Expected, FixtureError> {
    let destination = Destination::claim(out)?;
    let (mut shots, groups) = plan();
    shots.sort_by(|a, b| a.rel_path.cmp(&b.rel_path));

    let encoded = shots.par_iter().map(encode).collect::<Result<Vec<_>, _>>()?;

    let mut decoys = 0;
    let mut files = Vec::with_capacity(shots.len());
    for (shot, (bytes, width, height)) in shots.iter().zip(encoded) {
        let path = destination.write(&shot.rel_path, &bytes)?;
        let mtime_ms = match shot.time_source {
            TimeSource::Mtime => shot.captured_at_ms,
            TimeSource::Exif => {
                decoys += 1;
                DECOY_MTIME_MS + decoys * 3_600_000
            }
        };
        set_mtime(&path, mtime_ms)?;
        files.push(ExpectedFile {
            rel_path: shot.rel_path.clone(),
            scene: shot.scene_name.clone(),
            variant: shot.variant.clone(),
            captured_at_ms: shot.captured_at_ms,
            time_source: shot.time_source,
            width,
            height,
        });
    }

    let singles = files
        .iter()
        .filter(|f| f.variant == "single")
        .map(|f| f.rel_path.clone())
        .collect();
    let expected = Expected {
        burst_gap_secs: 2,
        similar_threshold: 10,
        duplicate_threshold: 4,
        files,
        groups,
        singles,
    };
    let mut json = serde_json::to_vec_pretty(&expected)?;
    json.push(b'\n');
    destination.write(EXPECTED_FILE, &json)?;
    Ok(expected)
}

fn set_mtime(path: &Path, unix_ms: i64) -> Result<(), FixtureError> {
    let modified = UNIX_EPOCH + Duration::from_millis(unix_ms.unsigned_abs());
    let file = std::fs::OpenOptions::new().write(true).open(path).map_err(io(path))?;
    file.set_modified(modified).map_err(io(path))
}

/// File bytes plus pixel dimensions.
fn encode(shot: &Shot) -> Result<(Vec<u8>, u32, u32), FixtureError> {
    let scene = render::scene(SEED.wrapping_add(shot.scene));
    let (image, quality): (RgbImage, u8) = match shot.look {
        Look::Plain => (scene, 92),
        Look::Blur(sigma) => (imageops::blur(&scene, f32::from(sigma)), 92),
        Look::OverExposed => (render::over_expose(&scene), 92),
        Look::Resized => (
            imageops::resize(
                &scene,
                render::WIDTH * 2 / 3,
                render::HEIGHT * 2 / 3,
                FilterType::Triangle,
            ),
            70,
        ),
    };
    let mut bytes = Vec::new();
    match shot.encoding {
        Encoding::Jpeg => JpegEncoder::new_with_quality(&mut bytes, quality).encode_image(&image)?,
        Encoding::Png => image.write_to(&mut Cursor::new(&mut bytes), ImageFormat::Png)?,
        Encoding::WebP => image.write_to(&mut Cursor::new(&mut bytes), ImageFormat::WebP)?,
    }
    // Only JPEG shots are planned with EXIF times.
    if shot.time_source == TimeSource::Exif {
        bytes = with_exif(&bytes, shot.captured_at_ms - EXIF_DAY_MS)?;
    }
    Ok((bytes, image.width(), image.height()))
}

/// Inserts an EXIF APP1 segment right after the JPEG start-of-image marker.
fn with_exif(jpeg: &[u8], millis_of_day: i64) -> Result<Vec<u8>, FixtureError> {
    let seconds = millis_of_day / 1000;
    let taken = format!(
        "{EXIF_DATE} {:02}:{:02}:{:02}",
        seconds / 3600,
        seconds / 60 % 60,
        seconds % 60
    );
    let field = |tag, text: String| exif::Field {
        tag,
        ifd_num: exif::In::PRIMARY,
        value: exif::Value::Ascii(vec![text.into_bytes()]),
    };
    let fields = [
        field(exif::Tag::DateTimeOriginal, taken),
        field(exif::Tag::OffsetTimeOriginal, "+00:00".to_owned()),
        field(exif::Tag::SubSecTimeOriginal, format!("{:03}", millis_of_day % 1000)),
    ];
    let mut writer = exif::experimental::Writer::new();
    fields.iter().for_each(|f| writer.push_field(f));
    let mut tiff = Cursor::new(Vec::new());
    writer.write(&mut tiff, false)?;
    let tiff = tiff.into_inner();

    let (start, rest) = jpeg.split_at(2);
    // A few dozen bytes: far below the segment limit.
    let length = (2 + 6 + tiff.len()) as u16;
    Ok([start, &[0xff, 0xe1], &length.to_be_bytes(), b"Exif\0\0", &tiff, rest].concat())
}
