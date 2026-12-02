mod common;

use std::fs;
use std::io::Cursor;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use bursthunter_engine::fixtures;
use bursthunter_engine::meta::{self, MetaError, Orientation, PhotoMeta, TimeSource};
use common::temp_dir;
use exif::{Field, In, Tag, Value};
use image::codecs::jpeg::JpegEncoder;
use image::codecs::png::PngEncoder;
use image::codecs::webp::WebPEncoder;
use image::{ExtendedColorType, ImageEncoder, Rgb, RgbImage};

const FORMATS: [&str; 3] = ["jpg", "png", "webp"];
const WIDTH: u32 = 64;
const HEIGHT: u32 = 40;

fn text(tag: Tag, value: &str) -> Field {
    Field {
        tag,
        ifd_num: In::PRIMARY,
        value: Value::Ascii(vec![value.as_bytes().to_vec()]),
    }
}

fn orientation(value: u16) -> Field {
    Field {
        tag: Tag::Orientation,
        ifd_num: In::PRIMARY,
        value: Value::Short(vec![value]),
    }
}

fn tiff(fields: &[Field]) -> Vec<u8> {
    let mut writer = exif::experimental::Writer::new();
    fields.iter().for_each(|f| writer.push_field(f));
    let mut out = Cursor::new(Vec::new());
    writer.write(&mut out, false).unwrap();
    out.into_inner()
}

fn encode(format: &str, exif: Option<Vec<u8>>) -> Vec<u8> {
    fn with(mut encoder: impl ImageEncoder, exif: Option<Vec<u8>>) {
        if let Some(exif) = exif {
            encoder.set_exif_metadata(exif).unwrap();
        }
        let image = RgbImage::from_fn(WIDTH, HEIGHT, |x, y| Rgb([x as u8 * 3, y as u8 * 5, (x ^ y) as u8]));
        encoder
            .write_image(&image, WIDTH, HEIGHT, ExtendedColorType::Rgb8)
            .unwrap();
    }
    let mut bytes = Vec::new();
    match format {
        "jpg" => with(JpegEncoder::new(&mut bytes), exif),
        "png" => with(PngEncoder::new(&mut bytes), exif),
        _ => with(WebPEncoder::new_lossless(&mut bytes), exif),
    }
    bytes
}

fn save(dir: &Path, name: &str, bytes: &[u8], mtime: SystemTime) -> PathBuf {
    let path = dir.join(name);
    fs::write(&path, bytes).unwrap();
    fs::File::options()
        .write(true)
        .open(&path)
        .unwrap()
        .set_modified(mtime)
        .unwrap();
    path
}

fn mtime() -> SystemTime {
    UNIX_EPOCH + Duration::new(1_500_000_000, 987_654_321)
}

const MTIME_MS: i64 = 1_500_000_000_987;

fn read(dir: &Path, format: &str, fields: &[Field]) -> PhotoMeta {
    let exif = (!fields.is_empty()).then(|| tiff(fields));
    meta::read(&save(dir, &format!("photo.{format}"), &encode(format, exif), mtime())).unwrap()
}

#[test]
fn exif_time_with_offset_and_subseconds_beats_mtime() {
    let tmp = temp_dir();
    for format in FORMATS {
        let found = read(
            tmp.path(),
            format,
            &[
                text(Tag::DateTimeOriginal, "2026:03:14 15:30:05"),
                text(Tag::OffsetTimeOriginal, "+05:30"),
                text(Tag::SubSecTimeOriginal, "25"),
            ],
        );
        assert_eq!(found.time_source, TimeSource::Exif, "{format}");
        // 2026-03-14T10:00:05.250Z
        assert_eq!(found.captured_at_ms, 1_773_482_405_250, "{format}");
        assert_eq!((found.width, found.height), (WIDTH, HEIGHT), "{format}");
    }
}

#[test]
fn exif_time_without_offset_is_local_wall_clock_time() {
    let tmp = temp_dir();
    let found = read(tmp.path(), "jpg", &[text(Tag::DateTimeOriginal, "2026:07:14 15:30:05")]);
    let local = jiff::civil::date(2026, 7, 14)
        .at(15, 30, 5, 0)
        .to_zoned_datetime(jiff::tz::TimeZone::system())
        .unwrap();
    assert_eq!(found.time_source, TimeSource::Exif);
    assert_eq!(found.captured_at_ms, local.timestamp().as_millisecond());
}

#[test]
fn without_exif_the_mtime_is_used() {
    let tmp = temp_dir();
    for format in FORMATS {
        let found = read(tmp.path(), format, &[]);
        assert_eq!(
            (found.time_source, found.captured_at_ms),
            (TimeSource::Mtime, MTIME_MS),
            "{format}"
        );
        assert_eq!(found.orientation, Orientation::NoTransforms);
    }
    // EXIF present, but no DateTimeOriginal: the other date tags do not count.
    let found = read(tmp.path(), "jpg", &[text(Tag::DateTime, "2026:03:14 15:30:05")]);
    assert_eq!(found.time_source, TimeSource::Mtime);

    let old = UNIX_EPOCH - Duration::from_millis(1_500);
    let path = save(tmp.path(), "old.jpg", &encode("jpg", None), old);
    assert_eq!(meta::read(&path).unwrap().captured_at_ms, -1_500);
}

#[test]
fn unusable_exif_dates_fall_back_to_mtime() {
    let tmp = temp_dir();
    for garbage in [
        "0000:00:00 00:00:00",
        "    :  :     :  :  ",
        "                   ",
        "2026:13:01 10:00:00",
        "2026:02:30 10:00:00",
        "2026:03:14 25:00:00",
        "0001:01:01 00:00:00",
        "2026-03-14T10:00:00",
        "2O26:03:14 10:00:00",
        "yesterday",
        "",
    ] {
        let found = read(tmp.path(), "jpg", &[text(Tag::DateTimeOriginal, garbage)]);
        assert_eq!(
            (found.time_source, found.captured_at_ms),
            (TimeSource::Mtime, MTIME_MS),
            "{garbage:?}"
        );
    }
    let wrong_type = Field {
        tag: Tag::DateTimeOriginal,
        ifd_num: In::PRIMARY,
        value: Value::Long(vec![7]),
    };
    assert_eq!(read(tmp.path(), "jpg", &[wrong_type]).time_source, TimeSource::Mtime);
}

#[test]
fn a_broken_exif_block_does_not_spoil_a_good_image() {
    let tmp = temp_dir();
    for format in FORMATS {
        for junk in [b"junk".to_vec(), b"MM\0*\xff\xff\xff\xff".to_vec()] {
            let path = save(
                tmp.path(),
                &format!("junk.{format}"),
                &encode(format, Some(junk)),
                mtime(),
            );
            let found = meta::read(&path).unwrap();
            assert_eq!(found.time_source, TimeSource::Mtime);
            assert_eq!((found.width, found.height), (WIDTH, HEIGHT));
        }
    }
}

#[test]
fn width_and_height_are_as_displayed() {
    let tmp = temp_dir();
    for format in FORMATS {
        for value in 0..=9 {
            let found = read(tmp.path(), format, &[orientation(value)]);
            let sideways = (5..=8).contains(&value);
            let expected = if sideways { (HEIGHT, WIDTH) } else { (WIDTH, HEIGHT) };
            assert_eq!((found.width, found.height), expected, "{format} orientation {value}");
        }
        assert_eq!(
            read(tmp.path(), format, &[orientation(6)]).orientation,
            Orientation::Rotate90
        );
    }
}

#[test]
fn dimensions_do_not_need_the_pixel_data() {
    let tmp = temp_dir();
    let png = encode("png", None);
    let path = save(tmp.path(), "cut.png", &png[..png.len() / 2], mtime());
    assert!(image::open(&path).is_err());
    let found = meta::read(&path).unwrap();
    assert_eq!((found.width, found.height), (WIDTH, HEIGHT));
}

#[test]
fn the_content_decides_the_format_not_the_name() {
    let tmp = temp_dir();
    let path = save(tmp.path(), "really_a_png.jpg", &encode("png", None), mtime());
    assert_eq!(meta::read(&path).unwrap().width, WIDTH);
}

#[test]
fn unreadable_files_are_typed_errors() {
    let tmp = temp_dir();
    for (name, bytes) in [
        ("empty.jpg", &b""[..]),
        ("noise.png", b"definitely not a picture"),
        ("stub.webp", b"RIFF"),
    ] {
        let error = meta::read(&save(tmp.path(), name, bytes, mtime())).unwrap_err();
        assert!(matches!(error, MetaError::Image { .. }), "{name}: {error}");
        assert!(error.to_string().contains(name));
    }
    let error = meta::read(&tmp.path().join("missing.jpg")).unwrap_err();
    assert!(matches!(error, MetaError::Io { .. }), "{error}");
}

#[test]
fn damaged_files_never_panic() {
    let tmp = temp_dir();
    let fields = [text(Tag::DateTimeOriginal, "2026:03:14 15:30:05"), orientation(6)];
    for format in FORMATS {
        let good = encode(format, Some(tiff(&fields)));
        let head = good.len().min(220);
        let cut = (0..head).map(|length| good[..length].to_vec());
        let flipped = (0..head).flat_map(|at| {
            [0x00, 0xff, good[at] ^ 0x80].map(|byte| {
                let mut bad = good.clone();
                bad[at] = byte;
                bad
            })
        });
        for (number, bytes) in cut.chain(flipped).enumerate() {
            let path = tmp.path().join(format!("bad.{format}"));
            fs::write(&path, bytes).unwrap();
            let outcome = std::panic::catch_unwind(|| meta::read(&path).map(drop));
            assert!(outcome.is_ok(), "{format} variant {number} panicked");
        }
    }
}

#[test]
fn matches_the_fixtures() {
    let tmp = temp_dir();
    let out = tmp.path().join("set");
    for file in fixtures::generate(&out).unwrap().files {
        let found = meta::read(&out.join(&file.rel_path)).unwrap();
        assert_eq!(
            (found.captured_at_ms, found.time_source, found.width, found.height),
            (file.captured_at_ms, file.time_source, file.width, file.height),
            "{}",
            file.rel_path
        );
    }
}
