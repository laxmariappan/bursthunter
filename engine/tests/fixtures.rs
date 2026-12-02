//! The fixtures are the ground truth for later engine tests, so their own properties are tested here.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io::BufReader;
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

use bursthunter_engine::fixtures::{self, EXPECTED_FILE, Expected, ExpectedFile, FixtureError, GroupKind, TimeSource};
use image::imageops::FilterType;
use image::{GrayImage, ImageReader};
use image_hasher::{HashAlg, HasherConfig};
use tempfile::TempDir;

fn temp_dir() -> TempDir {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../.bursthunter-data/fixtures");
    fs::create_dir_all(&root).unwrap();
    tempfile::Builder::new().prefix("test-").tempdir_in(root).unwrap()
}

fn generated() -> (TempDir, PathBuf, Expected) {
    let tmp = temp_dir();
    let out = tmp.path().join("set");
    let expected = fixtures::generate(&out).unwrap();
    (tmp, out, expected)
}

fn mtime_ms(path: &Path) -> i64 {
    let modified = fs::metadata(path).unwrap().modified().unwrap();
    i64::try_from(modified.duration_since(UNIX_EPOCH).unwrap().as_millis()).unwrap()
}

/// Every file below `dir`: relative path to (bytes, mtime in ms).
fn snapshot(dir: &Path) -> BTreeMap<String, (Vec<u8>, i64)> {
    fn walk(root: &Path, dir: &Path, found: &mut BTreeMap<String, (Vec<u8>, i64)>) {
        for entry in fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                walk(root, &path, found);
            } else {
                let rel = path.strip_prefix(root).unwrap().to_string_lossy().into_owned();
                // The marker and manifest keep their natural mtime.
                let is_photo = !rel.starts_with('.') && rel != EXPECTED_FILE;
                let mtime = if is_photo { mtime_ms(&path) } else { 0 };
                found.insert(rel, (fs::read(&path).unwrap(), mtime));
            }
        }
    }
    let mut found = BTreeMap::new();
    walk(dir, dir, &mut found);
    found
}

fn file<'a>(expected: &'a Expected, rel_path: &str) -> &'a ExpectedFile {
    expected.files.iter().find(|f| f.rel_path == rel_path).unwrap()
}

fn exif_text(path: &Path, tag: exif::Tag) -> Option<String> {
    let mut reader = BufReader::new(fs::File::open(path).unwrap());
    let data = exif::Reader::new().read_from_container(&mut reader).ok()?;
    match &data.get_field(tag, exif::In::PRIMARY)?.value {
        exif::Value::Ascii(parts) => Some(String::from_utf8(parts[0].clone()).unwrap()),
        _ => None,
    }
}

fn gray(path: &Path) -> GrayImage {
    ImageReader::open(path).unwrap().decode().unwrap().to_luma8()
}

/// Variance of the Laplacian after downscaling to a 512px longest edge (PRD F5).
fn sharpness(path: &Path, filter: FilterType) -> f64 {
    let full = image::open(path).unwrap();
    let small = if full.width().max(full.height()) > 512 {
        full.resize(512, 512, filter)
    } else {
        full
    };
    let g = small.to_luma8();
    let (w, h) = g.dimensions();
    let at = |x: u32, y: u32| f64::from(g.get_pixel(x, y)[0]);
    let mut values = Vec::new();
    for y in 1..h - 1 {
        for x in 1..w - 1 {
            values.push(at(x - 1, y) + at(x + 1, y) + at(x, y - 1) + at(x, y + 1) - 4.0 * at(x, y));
        }
    }
    let mean = values.iter().sum::<f64>() / values.len() as f64;
    values.iter().map(|v| (v - mean).powi(2)).sum::<f64>() / values.len() as f64
}

fn clipped_fraction(path: &Path) -> f64 {
    let g = gray(path);
    let clipped = g.pixels().filter(|p| p[0] < 5 || p[0] > 250).count();
    clipped as f64 / f64::from(g.width() * g.height())
}

#[test]
fn writes_the_described_files_and_expected_json() {
    let (_tmp, out, expected) = generated();

    assert_eq!(Expected::load(&out).unwrap(), expected);
    assert_eq!(expected.files.len(), 25);
    assert_eq!(expected.singles.len(), 5);
    let bursts = expected.groups.iter().filter(|g| g.kind == GroupKind::Burst).count();
    let duplicates = expected
        .groups
        .iter()
        .filter(|g| g.kind == GroupKind::Duplicate)
        .count();
    assert_eq!(
        (bursts, duplicates),
        (4, 1),
        "3 bursts + 1 exposure pair, 1 duplicate group"
    );

    let mut listed: Vec<&str> = expected.singles.iter().map(String::as_str).collect();
    for group in &expected.groups {
        assert!(group.members.contains(&group.best), "{}", group.name);
        listed.extend(group.members.iter().map(String::as_str));
    }
    let unique: BTreeSet<&str> = listed.iter().copied().collect();
    assert_eq!(unique.len(), listed.len(), "a photo is in at most one group");
    assert_eq!(unique, expected.files.iter().map(|f| f.rel_path.as_str()).collect());

    let on_disk: BTreeSet<String> = snapshot(&out)
        .into_keys()
        .filter(|p| !p.starts_with('.') && p != EXPECTED_FILE)
        .collect();
    assert_eq!(on_disk, unique.iter().map(|p| (*p).to_owned()).collect());

    for f in &expected.files {
        let img = image::open(out.join(&f.rel_path)).unwrap();
        assert_eq!((img.width(), img.height()), (f.width, f.height), "{}", f.rel_path);
    }
    let extensions: BTreeSet<&str> = unique.iter().map(|p| p.rsplit('.').next().unwrap()).collect();
    assert_eq!(extensions, BTreeSet::from(["JPG", "jpeg", "jpg", "png", "webp"]));
}

#[test]
fn every_run_produces_the_same_bytes_and_mtimes() {
    let (_tmp_a, out_a, _) = generated();
    let (_tmp_b, out_b, _) = generated();
    let first = snapshot(&out_a);
    assert_eq!(first, snapshot(&out_b));

    // Re-running over its own output is allowed and changes nothing, even if an mtime drifted.
    let drifted = fs::File::options()
        .write(true)
        .open(out_a.join("burst_b/b_1.jpg"))
        .unwrap();
    drifted.set_modified(UNIX_EPOCH).unwrap();
    fs::remove_file(out_a.join("burst_a/a_1.jpg")).unwrap();
    fixtures::generate(&out_a).unwrap();
    assert_eq!(first, snapshot(&out_a));
}

#[test]
fn capture_times_come_from_exif_or_from_mtime() {
    let (_tmp, out, expected) = generated();
    let sources: BTreeSet<bool> = expected
        .files
        .iter()
        .map(|f| f.time_source == TimeSource::Exif)
        .collect();
    assert_eq!(sources.len(), 2, "both paths are exercised");

    for f in &expected.files {
        let path = out.join(&f.rel_path);
        let original = exif_text(&path, exif::Tag::DateTimeOriginal);
        match f.time_source {
            TimeSource::Exif => {
                let seconds_of_day = f.captured_at_ms.rem_euclid(86_400_000) / 1000;
                let clock = format!(
                    "2026:03:14 {:02}:{:02}:{:02}",
                    seconds_of_day / 3600,
                    seconds_of_day / 60 % 60,
                    seconds_of_day % 60
                );
                assert_eq!(original.as_deref(), Some(clock.as_str()), "{}", f.rel_path);
                let subsec = format!("{:03}", f.captured_at_ms % 1000);
                assert_eq!(exif_text(&path, exif::Tag::SubSecTimeOriginal), Some(subsec));
                assert_eq!(
                    exif_text(&path, exif::Tag::OffsetTimeOriginal).as_deref(),
                    Some("+00:00")
                );
                assert!(
                    (mtime_ms(&path) - f.captured_at_ms).abs() > 86_400_000,
                    "mtime must mislead"
                );
            }
            TimeSource::Mtime => {
                assert_eq!(original, None, "{}", f.rel_path);
                assert_eq!(mtime_ms(&path), f.captured_at_ms, "{}", f.rel_path);
            }
        }
    }
}

#[test]
fn bursts_are_half_a_second_apart_and_separated_by_more_than_the_gap() {
    let (_tmp, _out, expected) = generated();
    let time = |p: &str| file(&expected, p).captured_at_ms;

    for group in expected.groups.iter().filter(|g| g.kind == GroupKind::Burst) {
        let times: Vec<i64> = group.members.iter().map(|p| time(p)).collect();
        assert!(times.windows(2).all(|w| w[1] - w[0] == 500), "{}", group.name);
        for other in expected.files.iter().filter(|f| !group.members.contains(&f.rel_path)) {
            assert!(
                times.iter().all(|t| (t - other.captured_at_ms).abs() > 2000),
                "{} is too close to {}",
                other.rel_path,
                group.name
            );
        }
    }
    let duplicate = expected.groups.iter().find(|g| g.kind == GroupKind::Duplicate).unwrap();
    let times: Vec<i64> = duplicate.members.iter().map(|p| time(p)).collect();
    assert!(
        times.windows(2).all(|w| w[1] - w[0] > 86_400_000),
        "only hash distance can group these"
    );

    // PRD §7: different content just past the gap, and different content inside the gap, both stay single.
    assert_eq!(time("singles/single_1.jpg") - time("burst_a/a_5.jpg"), 2500);
    assert_eq!(
        time("singles/nested/single_3.webp") - time("singles/single_2.png"),
        1000
    );
    for single in [
        "singles/single_1.jpg",
        "singles/single_2.png",
        "singles/nested/single_3.webp",
    ] {
        assert!(expected.singles.iter().any(|s| s == single));
    }
}

#[test]
fn dhash_keeps_groups_together_and_scenes_apart() {
    let (_tmp, out, expected) = generated();
    let hasher = HasherConfig::new()
        .hash_alg(HashAlg::Gradient)
        .hash_size(8, 8)
        .to_hasher();
    // Both ways the engine might feed the hasher: the full image or the 512px analysis image.
    for downscale in [false, true] {
        let hashes: BTreeMap<&str, _> = expected
            .files
            .iter()
            .map(|f| {
                let mut img = image::open(out.join(&f.rel_path)).unwrap();
                if downscale {
                    img = img.resize(512, 512, FilterType::Triangle);
                }
                (f.rel_path.as_str(), hasher.hash_image(&img))
            })
            .collect();
        let scene = |p: &str| file(&expected, p).scene.clone();
        let (mut widest_inside, mut closest_across) = (0, u32::MAX);
        for (a, hash_a) in &hashes {
            for (b, hash_b) in hashes.iter().filter(|(b, _)| *b > a) {
                let distance = hash_a.dist(hash_b);
                if scene(a) == scene(b) {
                    widest_inside = widest_inside.max(distance);
                    assert!(distance <= 10, "{a} / {b}: {distance}");
                } else {
                    closest_across = closest_across.min(distance);
                    assert!(distance > 10, "{a} / {b}: {distance}");
                }
            }
        }
        println!("downscale={downscale}: widest inside a scene {widest_inside}, closest across {closest_across}");

        let duplicate = expected.groups.iter().find(|g| g.kind == GroupKind::Duplicate).unwrap();
        for member in &duplicate.members {
            let distance = hashes[member.as_str()].dist(&hashes[duplicate.best.as_str()]);
            assert!(distance <= 4, "{member}: {distance}");
        }
    }
}

#[test]
fn the_expected_best_pick_wins_on_sharpness_and_exposure() {
    let (_tmp, out, expected) = generated();
    for filter in [FilterType::Triangle, FilterType::CatmullRom, FilterType::Lanczos3] {
        for burst in ["a", "b", "c"] {
            let group = expected
                .groups
                .iter()
                .find(|g| g.name == format!("burst_{burst}"))
                .unwrap();
            let mut by_variant: Vec<(&str, f64)> = group
                .members
                .iter()
                .map(|p| (file(&expected, p).variant.as_str(), sharpness(&out.join(p), filter)))
                .collect();
            by_variant.sort_by(|a, b| b.1.total_cmp(&a.1));
            let order: Vec<&str> = by_variant.iter().map(|v| v.0).collect();
            assert_eq!(
                order,
                ["sharp", "blur_sigma_1", "blur_sigma_2", "blur_sigma_3", "blur_sigma_4"]
            );
            assert_eq!(file(&expected, &group.best).variant, "sharp");
        }
        for group in &expected.groups {
            let best = sharpness(&out.join(&group.best), filter);
            for member in group.members.iter().filter(|m| **m != group.best) {
                let other = sharpness(&out.join(member), filter);
                if file(&expected, member).variant == "exact_copy" {
                    assert_eq!(
                        fs::read(out.join(member)).unwrap(),
                        fs::read(out.join(&group.best)).unwrap()
                    );
                } else {
                    println!("{filter:?} {member}: {:.2} of best", other / best);
                    assert!(other < best * 0.95, "{filter:?} {member}: {other} vs best {best}");
                }
            }
        }
    }
    for f in &expected.files {
        let clipped = clipped_fraction(&out.join(&f.rel_path));
        if f.variant == "over_exposed" {
            println!("over-exposed clipped fraction {clipped:.3}");
            assert!(clipped > 0.15, "{clipped}");
        } else {
            assert!(clipped < 0.01, "{}: {clipped}", f.rel_path);
        }
    }
}

#[test]
fn refuses_a_non_empty_directory_it_did_not_create() {
    let tmp = temp_dir();
    fs::write(tmp.path().join("holiday.jpg"), b"precious").unwrap();

    let error = fixtures::generate(tmp.path()).unwrap_err();

    assert!(matches!(error, FixtureError::NotOurDirectory(_)), "{error}");
    assert_eq!(snapshot(tmp.path()).into_keys().collect::<Vec<_>>(), ["holiday.jpg"]);
}

#[test]
fn never_overwrites_a_file_that_differs() {
    let (_tmp, out, _) = generated();
    fs::write(out.join("burst_a/a_1.jpg"), b"edited").unwrap();

    let error = fixtures::generate(&out).unwrap_err();

    assert!(matches!(error, FixtureError::WouldOverwrite(_)), "{error}");
    assert_eq!(fs::read(out.join("burst_a/a_1.jpg")).unwrap(), b"edited");
}

#[cfg(unix)]
#[test]
fn does_not_follow_a_symlinked_subdirectory() {
    let (tmp, out, _) = generated();
    let elsewhere = tmp.path().join("elsewhere");
    fs::create_dir(&elsewhere).unwrap();
    fs::remove_dir_all(out.join("burst_a")).unwrap();
    std::os::unix::fs::symlink(&elsewhere, out.join("burst_a")).unwrap();

    let error = fixtures::generate(&out).unwrap_err();

    assert!(matches!(error, FixtureError::WouldOverwrite(_)), "{error}");
    assert_eq!(fs::read_dir(&elsewhere).unwrap().count(), 0);
}

#[test]
fn refuses_to_write_inside_a_photos_library() {
    let tmp = temp_dir();
    for inside in [
        "Fake.photoslibrary",
        "Fake.PhotosLibrary/originals/x",
        "a/../Fake.photoslibrary/y",
    ] {
        let error = fixtures::generate(&tmp.path().join(inside)).unwrap_err();
        assert!(
            matches!(error, FixtureError::ForbiddenDestination { .. }),
            "{inside}: {error}"
        );
    }
    assert_eq!(fs::read_dir(tmp.path()).unwrap().count(), 0);
}
