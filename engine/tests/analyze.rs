mod common;

use std::collections::BTreeMap;
use std::fs;
use std::io::Cursor;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use bursthunter_engine::analyze::{self, Analysis, AnalyzeError, Options};
use bursthunter_engine::fixtures::{self, Expected, ExpectedFile, GroupKind};
use bursthunter_engine::hash::{ContentHash, PerceptualHash};
use bursthunter_engine::scan::scan;
use common::temp_dir;
use image::codecs::jpeg::JpegEncoder;
use image::imageops::FilterType;
use image::{DynamicImage, ImageEncoder, ImageFormat, Rgb, RgbImage};
use sha2::{Digest, Sha256};
use tempfile::TempDir;

struct Set {
    _tmp: TempDir,
    root: PathBuf,
    expected: Expected,
    results: BTreeMap<String, Analysis>,
}

impl Set {
    fn file(&self, rel_path: &str) -> &ExpectedFile {
        self.expected.files.iter().find(|f| f.rel_path == rel_path).unwrap()
    }

    fn variant(&self, group: &str, variant: &str) -> &Analysis {
        let file = self
            .expected
            .files
            .iter()
            .find(|f| f.scene == group && f.variant == variant)
            .unwrap();
        &self.results[&file.rel_path]
    }
}

fn analysed_fixtures() -> Set {
    let tmp = temp_dir();
    let root = tmp.path().join("set");
    let expected = fixtures::generate(&root).unwrap();
    let paths: Vec<PathBuf> = expected.files.iter().map(|f| root.join(&f.rel_path)).collect();
    let outcomes = analyze::analyze_batch(&paths, &Options::default(), |_| {}).unwrap();
    let results = expected
        .files
        .iter()
        .zip(outcomes)
        .map(|(f, outcome)| (f.rel_path.clone(), outcome.unwrap()))
        .collect();
    Set {
        _tmp: tmp,
        root,
        expected,
        results,
    }
}

fn one(path: &Path) -> Result<Analysis, AnalyzeError> {
    analyze::analyze_file(path, &Options::default())
}

fn write(dir: &Path, name: &str, bytes: &[u8]) -> PathBuf {
    let path = dir.join(name);
    fs::write(&path, bytes).unwrap();
    path
}

fn encode(image: &DynamicImage, format: ImageFormat) -> Vec<u8> {
    let mut bytes = Cursor::new(Vec::new());
    image.write_to(&mut bytes, format).unwrap();
    bytes.into_inner()
}

/// Gradients and hard-edged blocks, not symmetric under any rotation.
fn picture(width: u32, height: u32) -> DynamicImage {
    DynamicImage::ImageRgb8(RgbImage::from_fn(width, height, |x, y| {
        let block = if (x / 16 + y / 24) % 3 == 0 { 60 } else { 0 };
        let level = (x * 120 / width + y * y * 70 / (height * height) + 20 + block) as u8;
        Rgb([level, level, level])
    }))
}

#[test]
fn blurred_scores_lower_than_sharp_for_every_sigma() {
    let set = analysed_fixtures();
    for burst in ["burst_a", "burst_b", "burst_c"] {
        let sharp = set.variant(burst, "sharp");
        let mut previous = sharp.sharpness;
        for sigma in 1..=4 {
            let blurred = set.variant(burst, &format!("blur_sigma_{sigma}"));
            println!(
                "{burst} sigma {sigma}: {:.3} of sharp",
                blurred.sharpness / sharp.sharpness
            );
            assert!(blurred.sharpness < sharp.sharpness, "{burst} sigma {sigma}");
            assert!(
                blurred.sharpness < previous,
                "{burst}: sigma {sigma} not below the one before"
            );
            previous = blurred.sharpness;
        }
    }
}

#[test]
fn only_the_over_exposed_frame_is_penalised() {
    let set = analysed_fixtures();
    for (rel_path, result) in &set.results {
        let penalty = result.exposure_penalty;
        if set.file(rel_path).variant == "over_exposed" {
            assert!(penalty > 0.15 && penalty <= 1.0, "{penalty}");
        } else {
            assert!((0.0..0.01).contains(&penalty), "{rel_path}: {penalty}");
        }
    }
}

#[test]
fn clipping_means_below_5_or_above_250() {
    let tmp = temp_dir();
    for (level, clipped) in [
        (0, 1.0),
        (4, 1.0),
        (5, 0.0),
        (128, 0.0),
        (250, 0.0),
        (251, 1.0),
        (255, 1.0),
    ] {
        let flat = DynamicImage::ImageRgb8(RgbImage::from_pixel(600, 400, Rgb([level; 3])));
        let result = one(&write(
            tmp.path(),
            &format!("{level}.png"),
            &encode(&flat, ImageFormat::Png),
        ))
        .unwrap();
        assert_eq!(result.exposure_penalty, clipped, "level {level}");
        assert_eq!(result.sharpness, 0.0, "level {level}");
    }
}

#[test]
fn reports_capture_time_and_dimensions_for_every_format() {
    let set = analysed_fixtures();
    for f in &set.expected.files {
        let result = &set.results[&f.rel_path];
        assert_eq!(result.captured_at_ms, f.captured_at_ms, "{}", f.rel_path);
        assert_eq!(result.time_source, f.time_source, "{}", f.rel_path);
        assert_eq!((result.width, result.height), (f.width, f.height), "{}", f.rel_path);
    }
}

#[test]
fn perceptual_hashes_separate_scenes_at_the_prd_thresholds() {
    let set = analysed_fixtures();
    for (a, result_a) in &set.results {
        for (b, result_b) in &set.results {
            let distance = result_a.phash.distance(result_b.phash);
            if set.file(a).scene == set.file(b).scene {
                assert!(distance <= 10, "{a} / {b}: {distance}");
            } else {
                assert!(distance > 10, "{a} / {b}: {distance}");
            }
        }
    }
    let duplicates = set
        .expected
        .groups
        .iter()
        .find(|g| g.kind == GroupKind::Duplicate)
        .unwrap();
    for member in &duplicates.members {
        let distance = set.results[member].phash.distance(set.results[&duplicates.best].phash);
        assert!(distance <= 4, "{member}: {distance}");
    }
}

#[test]
fn content_hash_is_the_sha256_of_the_file() {
    let set = analysed_fixtures();
    for (rel_path, result) in &set.results {
        let digest = Sha256::digest(fs::read(set.root.join(rel_path)).unwrap());
        let hex: String = digest.iter().map(|b| format!("{b:02x}")).collect();
        assert_eq!(result.content_hash.to_string(), hex, "{rel_path}");
    }
    assert_eq!(
        set.variant("duplicates", "original").content_hash,
        set.variant("duplicates", "exact_copy").content_hash
    );
    assert_ne!(
        set.variant("duplicates", "original").content_hash,
        set.variant("duplicates", "resized").content_hash
    );
}

#[test]
fn a_smaller_copy_never_outscores_its_original() {
    let set = analysed_fixtures();
    let tmp = temp_dir();
    for burst in ["a_3.jpg", "c_5.jpg"] {
        let folder = format!("burst_{}", &burst[..1]);
        let path = set.root.join(&folder).join(burst);
        let original = one(&path).unwrap();
        let full = image::open(&path).unwrap();
        let mut previous = original.sharpness;
        for edge in [400, 256, 160] {
            let small = full.resize(edge, edge, FilterType::Lanczos3);
            let copy = one(&write(tmp.path(), "copy.png", &encode(&small, ImageFormat::Png))).unwrap();
            println!(
                "{burst} at {edge}px: {:.3} of the original",
                copy.sharpness / original.sharpness
            );
            assert!(copy.sharpness < previous, "{burst} at {edge}px");
            previous = copy.sharpness;
        }
    }
}

#[test]
fn exif_orientation_is_applied_before_measuring() {
    let tmp = temp_dir();
    let set = analysed_fixtures();
    let upright = image::open(set.root.join("burst_a/a_3.jpg")).unwrap();
    // Orientation 6: the viewer turns the stored pixels 90 degrees clockwise.
    let stored = upright.rotate270();

    let mut writer = exif::experimental::Writer::new();
    let field = exif::Field {
        tag: exif::Tag::Orientation,
        ifd_num: exif::In::PRIMARY,
        value: exif::Value::Short(vec![6]),
    };
    writer.push_field(&field);
    let mut tiff = Cursor::new(Vec::new());
    writer.write(&mut tiff, false).unwrap();

    let mut rotated = Vec::new();
    let mut encoder = JpegEncoder::new_with_quality(&mut rotated, 95);
    encoder.set_exif_metadata(tiff.into_inner()).unwrap();
    stored.write_with_encoder(encoder).unwrap();
    let mut plain = Vec::new();
    upright
        .write_with_encoder(JpegEncoder::new_with_quality(&mut plain, 95))
        .unwrap();

    let rotated = one(&write(tmp.path(), "rotated.jpg", &rotated)).unwrap();
    let plain = one(&write(tmp.path(), "plain.jpg", &plain)).unwrap();

    assert_eq!((rotated.width, rotated.height), (960, 720));
    assert!(rotated.phash.distance(plain.phash) <= 2);
    let stored = one(&write(tmp.path(), "stored.png", &encode(&stored, ImageFormat::Png))).unwrap();
    assert!(stored.phash.distance(plain.phash) > 10);
}

#[test]
fn extreme_sizes_are_analysed_without_failing() {
    let tmp = temp_dir();
    for (width, height) in [(1, 1), (2, 2), (3000, 1), (1, 3000), (4000, 8), (7, 5)] {
        let image = DynamicImage::ImageRgb8(RgbImage::from_pixel(width, height, Rgb([90, 120, 30])));
        let path = write(tmp.path(), "flat.png", &encode(&image, ImageFormat::Png));
        let result = one(&path).unwrap();
        assert_eq!((result.width, result.height), (width, height));
        assert_eq!(result.sharpness, 0.0, "{width}x{height}");
    }
}

#[test]
fn a_bad_file_is_a_typed_result_and_the_batch_goes_on() {
    let tmp = temp_dir();
    let good = encode(&picture(200, 150), ImageFormat::Png);
    fs::create_dir(tmp.path().join("folder.jpg")).unwrap();
    let paths = vec![
        write(tmp.path(), "a.png", &good),
        tmp.path().join("missing.jpg"),
        write(tmp.path(), "garbage.jpg", b"not an image at all"),
        write(tmp.path(), "empty.webp", b""),
        write(tmp.path(), "cut.png", &good[..good.len() / 2]),
        tmp.path().join("folder.jpg"),
        write(tmp.path(), "z.png", &good),
    ];

    let outcomes = analyze::analyze_batch(&paths, &Options::default(), |_| {}).unwrap();

    assert_eq!(outcomes.len(), paths.len());
    assert!(outcomes[0].is_ok() && outcomes[6].is_ok());
    assert!(matches!(outcomes[1], Err(AnalyzeError::Io { .. })), "{:?}", outcomes[1]);
    for index in [2, 3, 4] {
        assert!(
            matches!(outcomes[index], Err(AnalyzeError::Image { .. })),
            "{:?}",
            outcomes[index]
        );
    }
    assert!(
        matches!(outcomes[5], Err(AnalyzeError::NotAFile(_))),
        "{:?}",
        outcomes[5]
    );
    for (path, outcome) in paths.iter().zip(&outcomes) {
        if let Err(error) = outcome {
            assert_eq!(error.path(), path);
        }
    }
}

fn crc32(bytes: &[u8]) -> u32 {
    !bytes.iter().fold(!0u32, |crc, &byte| {
        (0..8).fold(crc ^ u32::from(byte), |c, _| {
            (c >> 1) ^ (0xedb8_8320 & (c & 1).wrapping_neg())
        })
    })
}

/// A tiny file whose header claims `width` x `height`.
fn png_bomb(width: u32, height: u32) -> Vec<u8> {
    let mut bytes = encode(&picture(8, 8), ImageFormat::Png);
    // Signature (8), IHDR length (4), "IHDR" (4), width, height, 5 more bytes, CRC.
    bytes[16..20].copy_from_slice(&width.to_be_bytes());
    bytes[20..24].copy_from_slice(&height.to_be_bytes());
    let crc = crc32(&bytes[12..29]);
    bytes[29..33].copy_from_slice(&crc.to_be_bytes());
    bytes
}

fn jpeg_bomb(width: u16, height: u16) -> Vec<u8> {
    let mut bytes = encode(&picture(8, 8), ImageFormat::Jpeg);
    let frame = bytes.windows(2).position(|w| w == [0xff, 0xc0]).unwrap();
    // Marker (2), length (2), precision (1), height, width.
    bytes[frame + 5..frame + 7].copy_from_slice(&height.to_be_bytes());
    bytes[frame + 7..frame + 9].copy_from_slice(&width.to_be_bytes());
    bytes
}

#[test]
fn decompression_bombs_are_refused_before_decoding() {
    let tmp = temp_dir();
    for (name, bytes) in [
        ("huge.png", png_bomb(60_000, 60_000)),
        ("wide.png", png_bomb(2_000_000_000, 1)),
        ("huge.jpg", jpeg_bomb(65_000, 65_000)),
    ] {
        let outcome = one(&write(tmp.path(), name, &bytes));
        assert!(
            matches!(outcome, Err(AnalyzeError::TooLarge { .. })),
            "{name}: {outcome:?}"
        );
    }
}

#[test]
fn size_limits_are_configurable() {
    let tmp = temp_dir();
    let bytes = encode(&picture(200, 100), ImageFormat::Png);
    let path = write(tmp.path(), "a.png", &bytes);
    let fits = Options {
        max_pixels: 20_000,
        max_file_bytes: bytes.len() as u64,
        ..Options::default()
    };
    assert!(analyze::analyze_file(&path, &fits).is_ok());
    for options in [
        Options {
            max_pixels: 19_999,
            ..fits.clone()
        },
        Options {
            max_file_bytes: bytes.len() as u64 - 1,
            ..fits.clone()
        },
    ] {
        let outcome = analyze::analyze_file(&path, &options);
        assert!(matches!(outcome, Err(AnalyzeError::TooLarge { .. })), "{outcome:?}");
    }
}

#[test]
fn progress_counts_every_file_once_in_order() {
    let tmp = temp_dir();
    let good = encode(&picture(100, 80), ImageFormat::Png);
    let paths: Vec<PathBuf> = (0..40)
        .map(|i| {
            let bytes: &[u8] = if i % 7 == 0 { b"broken" } else { &good };
            write(tmp.path(), &format!("{i}.png"), bytes)
        })
        .collect();
    let mut done = Vec::new();
    let mut seen = Vec::new();

    let outcomes = analyze::analyze_batch(&paths, &Options::default(), |progress| {
        assert_eq!(progress.total, 40);
        assert_eq!(progress.outcome.is_err(), progress.index % 7 == 0);
        done.push(progress.done);
        seen.push(progress.index);
    })
    .unwrap();

    assert_eq!(outcomes.len(), 40);
    assert_eq!(done, (1..=40).collect::<Vec<_>>());
    seen.sort_unstable();
    assert_eq!(seen, (0..40).collect::<Vec<_>>());
}

#[test]
fn results_do_not_depend_on_the_number_of_workers() {
    let set = analysed_fixtures();
    let paths: Vec<PathBuf> = set.results.keys().map(|p| set.root.join(p)).collect();
    for workers in [1, 3] {
        let options = Options {
            workers,
            ..Options::default()
        };
        let outcomes = analyze::analyze_batch(&paths, &options, |_| {}).unwrap();
        for (expected, outcome) in set.results.values().zip(outcomes) {
            assert_eq!(&outcome.unwrap(), expected);
        }
    }
}

#[test]
fn zero_workers_means_the_default_and_an_empty_batch_is_fine() {
    let options = Options {
        workers: 0,
        ..Options::default()
    };
    let none: [PathBuf; 0] = [];
    let outcomes = analyze::analyze_batch(&none, &options, |_| panic!("nothing to report")).unwrap();
    assert!(outcomes.is_empty());
}

#[test]
fn an_unchanged_file_can_be_recognised_without_reading_it() {
    let tmp = temp_dir();
    let path = write(tmp.path(), "a.png", &encode(&picture(100, 80), ImageFormat::Png));
    let stored = one(&path).unwrap().stamp;

    assert_eq!(scan(tmp.path()).unwrap().files[0].stamp(), stored);

    fs::File::options()
        .write(true)
        .open(&path)
        .unwrap()
        .set_modified(SystemTime::UNIX_EPOCH + Duration::from_secs(1_000))
        .unwrap();
    assert_ne!(scan(tmp.path()).unwrap().files[0].stamp(), stored);
}

#[test]
fn results_survive_serialisation() {
    let set = analysed_fixtures();
    for result in set.results.values() {
        let json = serde_json::to_string(result).unwrap();
        let back: Analysis = serde_json::from_str(&json).unwrap();
        // JSON may move a float by one unit in the last place.
        assert!((back.sharpness - result.sharpness).abs() < 1e-9);
        let back = Analysis {
            sharpness: result.sharpness,
            ..back
        };
        assert_eq!(&back, result);
        let value: serde_json::Value = serde_json::from_str(&json).unwrap();
        assert_eq!(value["phash"], result.phash.to_string());
        assert_eq!(value["content_hash"], result.content_hash.to_string());
    }
}

#[test]
fn perceptual_hashes_parse_back_from_hex() {
    let hash: PerceptualHash = "00ff10a0b0c0d0e1".parse().unwrap();
    assert_eq!(hash.to_string(), "00ff10a0b0c0d0e1");
    assert_eq!("00FF10A0B0C0D0E1".parse::<PerceptualHash>().unwrap(), hash);
    assert_eq!(hash.distance(hash), 0);
    let zero: PerceptualHash = "0000000000000000".parse().unwrap();
    let ones: PerceptualHash = "ffffffffffffffff".parse().unwrap();
    assert_eq!(zero.distance(ones), 64);
    assert_eq!(zero.distance("8000000000000001".parse().unwrap()), 2);

    for bad in [
        "",
        "0",
        "00ff10a0b0c0d0e",
        "00ff10a0b0c0d0e12",
        "+0ff10a0b0c0d0e1",
        "00ff10a0b0c0d0eg",
        "é0ff10a0b0c0d0e",
    ] {
        assert!(bad.parse::<PerceptualHash>().is_err(), "{bad:?}");
        assert!(serde_json::from_value::<PerceptualHash>(bad.into()).is_err(), "{bad:?}");
    }
}

#[test]
fn content_hashes_parse_back_from_hex() {
    let text = "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad";
    let hash: ContentHash = text.parse().unwrap();
    assert_eq!(hash.to_string(), text);
    for bad in ["", &text[1..], &format!("{text}0"), &text.replace('b', "x")] {
        assert!(bad.parse::<ContentHash>().is_err(), "{bad:?}");
    }
}
