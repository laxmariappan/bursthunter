mod common;

use std::fs;
use std::io::{self, Cursor};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use bursthunter_engine::analyze::{self, AnalyzeError, Options};
use bursthunter_engine::convert::{Converter, Sips};
use bursthunter_engine::meta::TimeSource;
use bursthunter_engine::scan::scan;
use bursthunter_engine::thumbs::ThumbCache;
use common::temp_dir;
use exif::{Field, In, Tag, Value};
use image::codecs::jpeg::JpegEncoder;
use image::{DynamicImage, ImageEncoder, ImageFormat, Rgb, RgbImage};
use sha2::{Digest, Sha256};
use tempfile::TempDir;

/// The start of a HEIF file; the rest is irrelevant to a fake converter.
const FAKE_HEIC: &[u8] = b"\0\0\0\x18ftypheic\0\0\0\0mif1heic-not-really";

#[derive(Debug)]
enum Behaviour {
    Convert,
    /// `sips` exits successfully without writing anything for some bad inputs.
    WriteNothing,
    WriteGarbage,
    Fail,
}

#[derive(Debug)]
struct Fake {
    behaviour: Behaviour,
    calls: AtomicUsize,
}

impl Converter for Fake {
    fn convert_to_jpeg(&self, input: &Path, output: &Path) -> io::Result<()> {
        assert_eq!(fs::read(input)?, FAKE_HEIC);
        self.calls.fetch_add(1, Ordering::SeqCst);
        match self.behaviour {
            Behaviour::Convert => fs::write(output, jpeg(&picture(), None)),
            Behaviour::WriteNothing => Ok(()),
            Behaviour::WriteGarbage => fs::write(output, b"half a file"),
            Behaviour::Fail => {
                fs::write(output, b"partial")?;
                Err(io::Error::other("conversion failed"))
            }
        }
    }
}

fn picture() -> DynamicImage {
    DynamicImage::ImageRgb8(RgbImage::from_fn(800, 600, |x, y| {
        Rgb([
            (x / 4) as u8,
            (y / 3) as u8,
            if (x / 40 + y / 40) % 2 == 0 { 40 } else { 200 },
        ])
    }))
}

fn jpeg(image: &DynamicImage, exif: Option<Vec<u8>>) -> Vec<u8> {
    let mut bytes = Vec::new();
    let mut encoder = JpegEncoder::new_with_quality(&mut bytes, 95);
    if let Some(exif) = exif {
        encoder.set_exif_metadata(exif).unwrap();
    }
    image.write_with_encoder(encoder).unwrap();
    bytes
}

fn mtime() -> SystemTime {
    UNIX_EPOCH + Duration::from_secs(1_500_000_000)
}

struct Setup {
    _tmp: TempDir,
    library: PathBuf,
    cache_dir: PathBuf,
}

fn setup() -> Setup {
    let tmp = temp_dir();
    let library = tmp.path().join("library");
    fs::create_dir(&library).unwrap();
    let cache_dir = tmp.path().join("cache");
    Setup {
        _tmp: tmp,
        library,
        cache_dir,
    }
}

impl Setup {
    fn heic(&self, bytes: &[u8]) -> PathBuf {
        let path = self.library.join("IMG_1.HEIC");
        fs::write(&path, bytes).unwrap();
        fs::File::options()
            .write(true)
            .open(&path)
            .unwrap()
            .set_modified(mtime())
            .unwrap();
        path
    }

    fn options(&self, converter: Arc<dyn Converter>) -> Options {
        let cache = ThumbCache::open(&self.cache_dir, &self.library)
            .unwrap()
            .with_converter(converter);
        Options {
            thumbnails: Some(cache),
            ..Options::default()
        }
    }

    fn cached(&self) -> Vec<String> {
        let mut names: Vec<String> = fs::read_dir(&self.cache_dir)
            .unwrap()
            .map(|e| e.unwrap().file_name().into_string().unwrap())
            .collect();
        names.sort();
        names
    }
}

fn fake(behaviour: Behaviour) -> Arc<Fake> {
    Arc::new(Fake {
        behaviour,
        calls: AtomicUsize::new(0),
    })
}

#[test]
fn without_a_converter_heic_is_unsupported() {
    let s = setup();
    let path = s.heic(FAKE_HEIC);
    let no_converter = Options {
        thumbnails: Some(ThumbCache::open(&s.cache_dir, &s.library).unwrap()),
        ..Options::default()
    };
    for options in [Options::default(), no_converter] {
        let outcome = analyze::analyze_file(&path, &options);
        assert!(
            matches!(&outcome, Err(AnalyzeError::Unsupported(p)) if *p == path),
            "{outcome:?}"
        );
    }
    assert!(s.cached().is_empty());
}

#[test]
fn a_heic_is_analysed_through_a_cached_jpeg_but_keeps_its_own_identity() {
    let s = setup();
    let path = s.heic(FAKE_HEIC);
    let converter = fake(Behaviour::Convert);
    let options = s.options(converter.clone());
    let cache = options.thumbnails.clone().unwrap();

    let result = analyze::analyze_file(&path, &options).unwrap();

    assert_eq!(result.stamp, scan(&s.library).unwrap().heic[0].stamp());
    let digest: String = Sha256::digest(FAKE_HEIC).iter().map(|b| format!("{b:02x}")).collect();
    assert_eq!(result.content_hash.to_string(), digest);
    // No EXIF in the original: the time is that of the original file, not of the conversion.
    assert_eq!(result.captured_at_ms, 1_500_000_000_000);
    assert_eq!(result.time_source, TimeSource::Mtime);
    assert_eq!((result.width, result.height), (800, 600));

    let converted = cache.converted(result.content_hash).unwrap();
    assert_eq!(image::open(&converted).unwrap().into_rgb8().dimensions(), (800, 600));
    let thumb = cache.get(result.content_hash).unwrap();
    assert_eq!(image::image_dimensions(&thumb).unwrap(), (400, 300));

    // Neither a new analysis nor a lost thumbnail converts again.
    fs::remove_file(&thumb).unwrap();
    assert_eq!(cache.thumbnail(&path, result.content_hash, &options).unwrap(), thumb);
    assert_eq!(analyze::analyze_file(&path, &options).unwrap(), result);
    assert_eq!(converter.calls.load(Ordering::SeqCst), 1);
    assert_eq!(s.cached().len(), 2);
    assert_eq!(fs::read(&path).unwrap(), FAKE_HEIC);
}

#[test]
fn a_failed_conversion_is_reported_and_leaves_nothing_behind() {
    for behaviour in [Behaviour::WriteNothing, Behaviour::WriteGarbage, Behaviour::Fail] {
        let s = setup();
        let path = s.heic(FAKE_HEIC);
        let outcome = analyze::analyze_file(&path, &s.options(fake(behaviour)));
        assert!(matches!(outcome, Err(AnalyzeError::Convert { .. })), "{outcome:?}");
        assert!(s.cached().is_empty(), "{:?}", s.cached());
    }
}

#[test]
fn other_formats_never_reach_the_converter() {
    let s = setup();
    let path = s.library.join("a.jpg");
    let mut bytes = Cursor::new(Vec::new());
    picture().write_to(&mut bytes, ImageFormat::Jpeg).unwrap();
    fs::write(&path, bytes.into_inner()).unwrap();
    let converter = fake(Behaviour::Fail);

    analyze::analyze_file(&path, &s.options(converter.clone())).unwrap();

    assert_eq!(converter.calls.load(Ordering::SeqCst), 0);
}

/// Runs the real tool where there is one (macOS).
#[test]
fn sips_converts_a_real_heic_keeping_capture_time_and_orientation() {
    let Some(sips) = Sips::find() else {
        eprintln!("skipped: no sips on this system");
        return;
    };
    let s = setup();
    let fields = [
        Field {
            tag: Tag::DateTimeOriginal,
            ifd_num: In::PRIMARY,
            value: Value::Ascii(vec![b"2026:03:14 10:00:05".to_vec()]),
        },
        Field {
            tag: Tag::OffsetTimeOriginal,
            ifd_num: In::PRIMARY,
            value: Value::Ascii(vec![b"+00:00".to_vec()]),
        },
        Field {
            tag: Tag::Orientation,
            ifd_num: In::PRIMARY,
            value: Value::Short(vec![6]),
        },
    ];
    let mut writer = exif::experimental::Writer::new();
    fields.iter().for_each(|f| writer.push_field(f));
    let mut tiff = Cursor::new(Vec::new());
    writer.write(&mut tiff, false).unwrap();
    let source = s.library.join("source.jpg");
    fs::write(&source, jpeg(&picture(), Some(tiff.into_inner()))).unwrap();
    let made = s.library.join("made.heic");
    let status = std::process::Command::new("/usr/bin/sips")
        .args(["-s", "format", "heic"])
        .arg(&source)
        .arg("--out")
        .arg(&made)
        .output()
        .unwrap();
    assert!(status.status.success() && made.exists(), "{status:?}");
    let path = s.heic(&fs::read(&made).unwrap());
    let options = s.options(Arc::new(sips));

    let result = analyze::analyze_file(&path, &options).unwrap();
    let original = analyze::analyze_file(&source, &Options::default()).unwrap();

    assert_eq!(result.captured_at_ms, 1_773_482_405_000);
    assert_eq!(result.time_source, TimeSource::Exif);
    assert_eq!((result.width, result.height), (600, 800));
    assert!(result.phash.distance(original.phash) <= 4);
    let thumb = options.thumbnails.unwrap().get(result.content_hash).unwrap();
    assert_eq!(image::image_dimensions(thumb).unwrap(), (300, 400));

    // sips exits successfully without output for some inputs; that must not pass as a conversion.
    let broken = s.heic(FAKE_HEIC);
    let outcome = analyze::analyze_file(&broken, &s.options(Arc::new(Sips::find().unwrap())));
    assert!(matches!(outcome, Err(AnalyzeError::Convert { .. })), "{outcome:?}");
    assert!(s.cached().iter().all(|name| !name.contains("tmp")), "{:?}", s.cached());
}
