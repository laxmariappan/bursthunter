mod common;

use std::fs;
use std::io::{Cursor, ErrorKind};
use std::path::{Path, PathBuf};

use bursthunter_engine::analyze::{self, AnalyzeError, Options};
use bursthunter_engine::fixtures;
use bursthunter_engine::hash::ContentHash;
use bursthunter_engine::thumbs::{CacheError, THUMB_EDGE, ThumbCache, ThumbError};
use common::temp_dir;
use exif::{Field, In, Tag, Value};
use image::codecs::jpeg::{JpegDecoder, JpegEncoder};
use image::{DynamicImage, ImageDecoder, ImageEncoder, ImageFormat, Rgb, RgbImage, Rgba, RgbaImage};
use rayon::prelude::*;
use tempfile::TempDir;

/// A library folder and a cache folder side by side.
struct Setup {
    tmp: TempDir,
    library: PathBuf,
    cache: ThumbCache,
}

fn setup() -> Setup {
    let tmp = temp_dir();
    let library = tmp.path().join("library");
    fs::create_dir(&library).unwrap();
    let cache = ThumbCache::open(&tmp.path().join("data/thumbs"), &library).unwrap();
    Setup { tmp, library, cache }
}

impl Setup {
    fn photo(&self, name: &str, bytes: &[u8]) -> (PathBuf, ContentHash) {
        let path = self.library.join(name);
        fs::write(&path, bytes).unwrap();
        let hash = analyze::analyze_file(&path, &Options::default()).unwrap().content_hash;
        (path, hash)
    }

    fn thumbnail(&self, name: &str, bytes: &[u8]) -> PathBuf {
        let (path, hash) = self.photo(name, bytes);
        self.cache.thumbnail(&path, hash, &Options::default()).unwrap()
    }
}

fn picture(width: u32, height: u32) -> DynamicImage {
    DynamicImage::ImageRgb8(RgbImage::from_fn(width, height, |x, y| {
        Rgb([(x * 255 / width) as u8, (y * 255 / height) as u8, 90])
    }))
}

fn encode(image: &DynamicImage, format: ImageFormat) -> Vec<u8> {
    let mut bytes = Cursor::new(Vec::new());
    image.write_to(&mut bytes, format).unwrap();
    bytes.into_inner()
}

fn jpeg_with(image: &DynamicImage, exif: Option<Vec<u8>>, icc: Option<Vec<u8>>) -> Vec<u8> {
    let mut bytes = Vec::new();
    let mut encoder = JpegEncoder::new_with_quality(&mut bytes, 95);
    if let Some(exif) = exif {
        encoder.set_exif_metadata(exif).unwrap();
    }
    if let Some(icc) = icc {
        encoder.set_icc_profile(icc).unwrap();
    }
    image.write_with_encoder(encoder).unwrap();
    bytes
}

fn tiff(fields: &[Field]) -> Vec<u8> {
    let mut writer = exif::experimental::Writer::new();
    fields.iter().for_each(|f| writer.push_field(f));
    let mut out = Cursor::new(Vec::new());
    writer.write(&mut out, false).unwrap();
    out.into_inner()
}

fn field(tag: Tag, value: Value) -> Field {
    Field {
        tag,
        ifd_num: In::PRIMARY,
        value,
    }
}

fn names(dir: &Path) -> Vec<String> {
    let mut names: Vec<String> = fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap().file_name().into_string().unwrap())
        .collect();
    names.sort();
    names
}

fn dimensions(path: &Path) -> (u32, u32) {
    image::image_dimensions(path).unwrap()
}

#[test]
fn the_longest_edge_becomes_400_and_the_shape_is_kept() {
    let s = setup();
    assert_eq!(THUMB_EDGE, 400);
    for (size, expected) in [
        ((1200, 800), (400, 267)),
        ((800, 1200), (267, 400)),
        ((401, 401), (400, 400)),
        ((3000, 2), (400, 1)),
    ] {
        let thumb = s.thumbnail("a.png", &encode(&picture(size.0, size.1), ImageFormat::Png));
        assert_eq!(dimensions(&thumb), expected, "{size:?}");
        let bytes = fs::read(thumb).unwrap();
        assert_eq!(image::guess_format(&bytes).unwrap(), ImageFormat::Jpeg);
    }
}

#[test]
fn small_photos_are_not_scaled_up() {
    let s = setup();
    for size in [(100, 60), (400, 300), (1, 1)] {
        let thumb = s.thumbnail("a.png", &encode(&picture(size.0, size.1), ImageFormat::Png));
        assert_eq!(dimensions(&thumb), size);
    }
}

#[test]
fn the_cache_key_is_the_content_hash_and_existing_thumbnails_are_reused() {
    let s = setup();
    let bytes = encode(&picture(900, 600), ImageFormat::Jpeg);
    let (first, hash) = s.photo("a.jpg", &bytes);
    let (copy, copy_hash) = s.photo("copy.jpg", &bytes);
    assert_eq!(hash, copy_hash);
    assert_eq!(s.cache.get(hash), None);

    let thumb = s.cache.thumbnail(&first, hash, &Options::default()).unwrap();
    assert_eq!(thumb, s.cache.dir().join(format!("{hash}.jpg")));
    assert_eq!(thumb, s.cache.path(hash));
    assert_eq!(s.cache.get(hash), Some(thumb.clone()));

    let old = std::time::UNIX_EPOCH + std::time::Duration::from_secs(1_000_000);
    fs::File::options()
        .write(true)
        .open(&thumb)
        .unwrap()
        .set_modified(old)
        .unwrap();
    assert_eq!(s.cache.thumbnail(&copy, hash, &Options::default()).unwrap(), thumb);
    // A cached thumbnail is served even if the photo has since gone.
    fs::remove_file(&first).unwrap();
    assert_eq!(s.cache.thumbnail(&first, hash, &Options::default()).unwrap(), thumb);
    assert_eq!(fs::metadata(&thumb).unwrap().modified().unwrap(), old);
    assert_eq!(names(s.cache.dir()), [format!("{hash}.jpg")]);
}

#[test]
fn a_damaged_cache_entry_is_made_again() {
    let s = setup();
    let (path, hash) = s.photo("a.png", &encode(&picture(900, 600), ImageFormat::Png));
    let thumb = s.cache.thumbnail(&path, hash, &Options::default()).unwrap();
    let good = fs::read(&thumb).unwrap();
    for damaged in [&b""[..], &good[..good.len() / 2]] {
        fs::write(&thumb, damaged).unwrap();
        assert_eq!(s.cache.get(hash), None);
        s.cache.thumbnail(&path, hash, &Options::default()).unwrap();
        assert_eq!(fs::read(&thumb).unwrap(), good);
    }
}

#[cfg(unix)]
#[test]
fn a_symlink_in_the_cache_is_replaced_not_written_through() {
    let s = setup();
    let (path, hash) = s.photo("a.png", &encode(&picture(900, 600), ImageFormat::Png));
    let original = fs::read(&path).unwrap();
    std::os::unix::fs::symlink(&path, s.cache.path(hash)).unwrap();
    assert_eq!(s.cache.get(hash), None);

    let thumb = s.cache.thumbnail(&path, hash, &Options::default()).unwrap();

    assert!(fs::symlink_metadata(thumb).unwrap().is_file());
    assert_eq!(fs::read(&path).unwrap(), original);
}

#[test]
fn a_photo_that_changed_since_it_was_analysed_is_not_cached_under_the_old_hash() {
    let s = setup();
    let (path, hash) = s.photo("a.png", &encode(&picture(900, 600), ImageFormat::Png));
    fs::write(&path, encode(&picture(600, 900), ImageFormat::Png)).unwrap();

    let outcome = s.cache.thumbnail(&path, hash, &Options::default());

    assert!(
        matches!(&outcome, Err(ThumbError::Changed(p)) if *p == path),
        "{outcome:?}"
    );
    assert!(names(s.cache.dir()).is_empty());
}

#[test]
fn exif_orientation_is_applied() {
    let s = setup();
    // Stored 800x400, left half red. Orientation 6 turns it clockwise: red ends up on top.
    let stored = DynamicImage::ImageRgb8(RgbImage::from_fn(800, 400, |x, _| {
        if x < 400 {
            Rgb([220, 20, 20])
        } else {
            Rgb([20, 20, 220])
        }
    }));
    let exif = tiff(&[field(Tag::Orientation, Value::Short(vec![6]))]);

    let thumb = image::open(s.thumbnail("a.jpg", &jpeg_with(&stored, Some(exif), None)))
        .unwrap()
        .into_rgb8();

    assert_eq!(thumb.dimensions(), (200, 400));
    assert!(thumb.get_pixel(100, 50)[0] > 180);
    assert!(thumb.get_pixel(100, 350)[2] > 180);
}

#[test]
fn exif_and_gps_are_not_copied_into_the_thumbnail() {
    let s = setup();
    let exif = tiff(&[
        field(
            Tag::DateTimeOriginal,
            Value::Ascii(vec![b"2026:03:14 10:00:05".to_vec()]),
        ),
        field(Tag::GPSLatitudeRef, Value::Ascii(vec![b"N".to_vec()])),
        field(Tag::Model, Value::Ascii(vec![b"SecretCam".to_vec()])),
    ]);
    let source = jpeg_with(&picture(900, 600), Some(exif), None);
    assert!(
        exif::Reader::new()
            .read_from_container(&mut Cursor::new(&source))
            .is_ok()
    );

    let bytes = fs::read(s.thumbnail("a.jpg", &source)).unwrap();

    let found = exif::Reader::new().read_from_container(&mut Cursor::new(&bytes));
    assert!(found.is_err());
    for secret in [&b"Exif"[..], b"SecretCam", b"2026:03:14"] {
        assert!(!bytes.windows(secret.len()).any(|w| w == secret));
    }
}

#[test]
fn an_rgb_colour_profile_is_kept_so_colours_do_not_shift() {
    let s = setup();
    let mut profile = vec![0u8; 128];
    profile[16..20].copy_from_slice(b"RGB ");
    let source = jpeg_with(&picture(900, 600), None, Some(profile.clone()));

    let bytes = fs::read(s.thumbnail("a.jpg", &source)).unwrap();

    let mut decoder = JpegDecoder::new(Cursor::new(bytes)).unwrap();
    assert_eq!(decoder.icc_profile().unwrap(), Some(profile.clone()));

    // A gray profile would not describe the RGB thumbnail.
    profile[16..20].copy_from_slice(b"GRAY");
    let source = jpeg_with(&picture(900, 601), None, Some(profile));
    let bytes = fs::read(s.thumbnail("b.jpg", &source)).unwrap();
    let mut decoder = JpegDecoder::new(Cursor::new(bytes)).unwrap();
    assert_eq!(decoder.icc_profile().unwrap(), None);
}

#[test]
fn transparent_pixels_become_white() {
    let s = setup();
    // Left half fully transparent (with black underneath), right half half-transparent black.
    let image = DynamicImage::ImageRgba8(RgbaImage::from_fn(800, 400, |x, _| {
        Rgba([0, 0, 0, if x < 400 { 0 } else { 128 }])
    }));
    let deep = DynamicImage::ImageRgba16(image.to_rgba16());
    for (name, source) in [
        ("a.png", encode(&image, ImageFormat::Png)),
        ("a.webp", encode(&image, ImageFormat::WebP)),
        ("deep.png", encode(&deep, ImageFormat::Png)),
        (
            "gray.png",
            encode(&DynamicImage::ImageLumaA8(image.to_luma_alpha8()), ImageFormat::Png),
        ),
    ] {
        let thumb = image::open(s.thumbnail(name, &source)).unwrap().into_rgb8();
        assert_eq!(thumb.dimensions(), (400, 200), "{name}");
        assert!(thumb.get_pixel(100, 100)[0] >= 253, "{name}");
        assert!(thumb.get_pixel(300, 100)[0].abs_diff(127) <= 3, "{name}");
    }
}

#[test]
fn the_cache_may_not_be_inside_the_library() {
    let tmp = temp_dir();
    let library = tmp.path().join("Library");
    fs::create_dir_all(library.join("sub")).unwrap();
    let mut forbidden = vec![
        library.clone(),
        library.join("thumbs"),
        library.join("sub/deeper/thumbs"),
        tmp.path().join("elsewhere/../Library/thumbs"),
        tmp.path().join("Other.photoslibrary/thumbs"),
        tmp.path().join("x.PhotosLibrary"),
    ];
    // The default macOS file system ignores case.
    if tmp.path().join("LIBRARY").exists() {
        forbidden.push(tmp.path().join("LIBRARY/thumbs"));
    }
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(library.join("sub"), tmp.path().join("link")).unwrap();
        forbidden.push(tmp.path().join("link/thumbs"));
    }
    for cache in forbidden {
        let outcome = ThumbCache::open(&cache, &library);
        assert!(
            matches!(outcome, Err(CacheError::Forbidden { .. })),
            "{cache:?}: {outcome:?}"
        );
    }
    assert_eq!(names(&library), ["sub"]);
    assert!(names(&library.join("sub")).is_empty());
    assert!(!tmp.path().join("Other.photoslibrary").exists());

    // Next to the library, or around it, is fine.
    assert!(ThumbCache::open(&tmp.path().join("Library-thumbs"), &library).is_ok());
    assert!(ThumbCache::open(tmp.path(), &library).is_ok());
}

#[test]
fn a_cache_cannot_be_opened_for_a_library_that_cannot_be_checked() {
    let tmp = temp_dir();
    let outcome = ThumbCache::open(&tmp.path().join("thumbs"), &tmp.path().join("missing"));
    assert!(
        matches!(&outcome, Err(CacheError::Io { source, .. }) if source.kind() == ErrorKind::NotFound),
        "{outcome:?}"
    );
    assert!(!tmp.path().join("thumbs").exists());
}

#[test]
fn bad_photos_give_typed_errors() {
    let s = setup();
    let (path, hash) = s.photo("a.png", &encode(&picture(200, 100), ImageFormat::Png));
    let small = Options {
        max_pixels: 100,
        ..Options::default()
    };
    let outcome = s.cache.thumbnail(&path, hash, &small);
    assert!(
        matches!(outcome, Err(ThumbError::Photo(AnalyzeError::TooLarge { .. }))),
        "{outcome:?}"
    );

    let outcome = s
        .cache
        .thumbnail(&s.library.join("missing.png"), hash, &Options::default());
    assert!(
        matches!(outcome, Err(ThumbError::Photo(AnalyzeError::Io { .. }))),
        "{outcome:?}"
    );
    assert!(names(s.cache.dir()).is_empty());
}

#[test]
fn a_failed_write_is_reported_and_leaves_nothing_behind() {
    let s = setup();
    let (path, hash) = s.photo("a.png", &encode(&picture(200, 100), ImageFormat::Png));
    // A folder where the thumbnail should go: the final rename fails.
    fs::create_dir(s.cache.path(hash)).unwrap();

    let outcome = s.cache.thumbnail(&path, hash, &Options::default());

    assert!(matches!(outcome, Err(ThumbError::Write { .. })), "{outcome:?}");
    assert_eq!(names(s.cache.dir()), [format!("{hash}.jpg")]);
}

#[test]
fn concurrent_requests_for_the_same_content_are_safe() {
    let s = setup();
    let (path, hash) = s.photo("a.png", &encode(&picture(900, 600), ImageFormat::Png));

    let thumbs: Vec<PathBuf> = (0..64)
        .into_par_iter()
        .map(|_| s.cache.thumbnail(&path, hash, &Options::default()).unwrap())
        .collect();

    assert!(thumbs.iter().all(|t| *t == s.cache.path(hash)));
    assert_eq!(names(s.cache.dir()), [format!("{hash}.jpg")]);
    assert_eq!(dimensions(&thumbs[0]), (400, 267));
}

#[test]
fn a_batch_analysis_writes_the_thumbnails_without_changing_the_results() {
    let s = setup();
    let root = s.tmp.path().join("set");
    let expected = fixtures::generate(&root).unwrap();
    let paths: Vec<PathBuf> = expected.files.iter().map(|f| root.join(&f.rel_path)).collect();
    let cache = ThumbCache::open(&s.tmp.path().join("fixture-thumbs"), &root).unwrap();
    let options = Options {
        thumbnails: Some(cache.clone()),
        ..Options::default()
    };

    let plain = analyze::analyze_batch(&paths, &Options::default(), |_| {}).unwrap();
    let with = analyze::analyze_batch(&paths, &options, |progress| {
        assert!(progress.thumbnail_error.is_none(), "{:?}", progress.thumbnail_error);
    })
    .unwrap();

    for (plain, with) in plain.into_iter().zip(with) {
        let (plain, with) = (plain.unwrap(), with.unwrap());
        assert_eq!(plain, with);
        let thumb = cache.get(with.content_hash).unwrap();
        let (width, height) = dimensions(&thumb);
        assert_eq!(width.max(height), with.width.max(with.height).min(THUMB_EDGE));
    }
    assert!(
        names(cache.dir())
            .iter()
            .all(|name| name.ends_with(".jpg") && !name.starts_with('.'))
    );
}

#[test]
fn a_thumbnail_that_cannot_be_written_does_not_fail_the_analysis() {
    let s = setup();
    let (path, hash) = s.photo("a.png", &encode(&picture(200, 100), ImageFormat::Png));
    fs::create_dir(s.cache.path(hash)).unwrap();
    let options = Options {
        thumbnails: Some(s.cache.clone()),
        ..Options::default()
    };
    let mut reported = 0;

    let outcomes = analyze::analyze_batch(&[path], &options, |progress| {
        assert!(matches!(progress.thumbnail_error, Some(ThumbError::Write { .. })));
        reported += 1;
    })
    .unwrap();

    assert!(outcomes[0].is_ok());
    assert_eq!(reported, 1);
}
