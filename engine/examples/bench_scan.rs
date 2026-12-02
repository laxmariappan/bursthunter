//! Times a scan of generated 12 megapixel JPEGs: scan, analysis with and without thumbnails, grouping.
//!
//! `cargo run --release --manifest-path engine/Cargo.toml --example bench_scan -- [N]`
//!
//! The photos are written to a new folder under `.bursthunter-data/bench/`, which is removed at the end (an
//! interrupted run leaves it behind). They are still in the file cache when they are read, so disk speed is
//! not measured.

use std::error::Error;
use std::fs::{self, File};
use std::io::{Cursor, Write};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::mpsc::{self, RecvTimeoutError};
use std::time::{Duration, Instant};

use bursthunter_engine::analyze::{self, Analysis, Options};
use bursthunter_engine::group::{self, Candidate, Settings};
use bursthunter_engine::scan::scan;
use bursthunter_engine::thumbs::ThumbCache;
use exif::{Field, In, Tag, Value};
use image::codecs::jpeg::JpegEncoder;
use image::{Rgb, RgbImage};
use rayon::prelude::*;

/// A phone's 12 megapixels.
const WIDTH: u32 = 4032;
const HEIGHT: u32 = 3024;
const DEFAULT_COUNT: usize = 1000;
const MAX_COUNT: usize = 10_000;
/// Different pictures; files beyond that reuse their pixels, with their own EXIF block and so their own hash.
const VARIANTS: usize = 24;
const BURST: usize = 8;

type Result<T> = std::result::Result<T, Box<dyn Error + Send + Sync>>;

fn main() -> Result<()> {
    let count = match std::env::args().nth(1) {
        Some(text) => text.parse()?,
        None => DEFAULT_COUNT,
    };
    if !(1..=MAX_COUNT).contains(&count) {
        return Err(format!("N must be from 1 to {MAX_COUNT}").into());
    }
    if cfg!(debug_assertions) {
        eprintln!("warning: not a release build, the numbers will mean little");
    }

    let bench = Path::new(env!("CARGO_MANIFEST_DIR")).join("../.bursthunter-data/bench");
    fs::create_dir_all(&bench)?;
    // Removed when dropped, also if something below fails.
    let work = tempfile::Builder::new().prefix("run-").tempdir_in(&bench)?;
    let library = work.path().join("library");
    fs::create_dir(&library)?;

    let started = Instant::now();
    let bytes = generate(&library, count)?;
    println!(
        "generated {count} JPEGs of {WIDTH}x{HEIGHT}, {:.1} MB each, in {:.1} s",
        bytes as f64 / count as f64 / 1e6,
        started.elapsed().as_secs_f64()
    );

    let started = Instant::now();
    let found = scan(&library)?;
    let scanning = started.elapsed();
    let paths: Vec<PathBuf> = found.files.iter().map(|f| library.join(&f.rel_path)).collect();
    if paths.len() != count {
        return Err(format!("the scan found {} of {count} photos", paths.len()).into());
    }
    println!("scan: {:.3} s", scanning.as_secs_f64());

    let cache = ThumbCache::open(&work.path().join("thumbs"), &library)?;
    for (label, thumbnails) in [("without thumbnails", None), ("with thumbnails", Some(cache.clone()))] {
        let options = Options {
            thumbnails,
            ..Options::default()
        };
        let (outcome, peak) = watching_memory(|| analyse(&paths, &options));
        let (analyses, analysing) = outcome?;

        let started = Instant::now();
        let candidates: Vec<Candidate<'_>> = found
            .files
            .iter()
            .zip(&analyses)
            .map(|(file, analysis)| Candidate::new(&file.rel_path, analysis))
            .collect();
        let groups = group::group(&candidates, &Settings::default());
        let grouping = started.elapsed();

        if options.thumbnails.is_some() && analyses.iter().any(|a| cache.get(a.content_hash).is_none()) {
            return Err("some thumbnails are missing".into());
        }
        let total = (scanning + analysing + grouping).as_secs_f64();
        let memory = peak.map_or_else(|| "unknown".to_owned(), |kb| format!("{} MB", kb / 1024));
        println!(
            "{label}: {:.0} images/s (analyse {:.2} s, group {:.3} s into {} groups, total {total:.2} s, peak memory {memory})",
            count as f64 / total,
            analysing.as_secs_f64(),
            grouping.as_secs_f64(),
            groups.len(),
        );
    }
    work.close()?;
    Ok(())
}

fn analyse(paths: &[PathBuf], options: &Options) -> Result<(Vec<Analysis>, Duration)> {
    let mut failed_thumbnails = 0usize;
    let started = Instant::now();
    let outcomes = analyze::analyze_batch(paths, options, |progress| {
        failed_thumbnails += usize::from(progress.thumbnail_error.is_some());
    })?;
    let elapsed = started.elapsed();
    if failed_thumbnails > 0 {
        return Err(format!("{failed_thumbnails} thumbnails failed").into());
    }
    let analyses = outcomes.into_iter().collect::<std::result::Result<_, _>>()?;
    Ok((analyses, elapsed))
}

/// Writes `count` photos taken in bursts, and returns their total size.
fn generate(library: &Path, count: usize) -> Result<u64> {
    let variants: Vec<Vec<u8>> = (0..VARIANTS.min(count.div_ceil(BURST)))
        .into_par_iter()
        .map(|seed| picture(seed as u64))
        .collect::<Result<_>>()?;
    (0..count)
        .into_par_iter()
        .map(|index| {
            let burst = index / BURST;
            let jpeg = &variants[burst % variants.len()];
            let exif = exif_segment(burst, index % BURST)?;
            let mut file = File::create_new(library.join(format!("IMG_{index:05}.jpg")))?;
            // The EXIF block goes right after the two-byte start marker.
            for part in [&jpeg[..2], &exif, &jpeg[2..]] {
                file.write_all(part)?;
            }
            Ok((jpeg.len() + exif.len()) as u64)
        })
        .sum()
}

/// A seeded scene: gradients, blocks of detail and sensor-like noise.
fn picture(seed: u64) -> Result<Vec<u8>> {
    let mut state = seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1;
    let block = 80 + (seed as u32 * 37) % 240;
    let image = RgbImage::from_fn(WIDTH, HEIGHT, |x, y| {
        // xorshift64
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        let noise = (state % 13) as u32;
        let checker = ((x / block + y / (block / 2 + 1) + seed as u32) % 3) * 35;
        let red = x * 140 / WIDTH + checker + noise;
        let green = y * 140 / HEIGHT + checker + noise;
        let blue = (x + y * (1 + seed as u32 % 5)) % 1024 / 8 + 20 + noise;
        Rgb([red as u8 + 10, green as u8 + 10, blue as u8])
    });
    let mut bytes = Vec::new();
    image.write_with_encoder(JpegEncoder::new_with_quality(&mut bytes, 90))?;
    Ok(bytes)
}

/// An `APP1` segment: eight shots in under two seconds, a minute between bursts, every other burst upright.
fn exif_segment(burst: usize, shot: usize) -> Result<Vec<u8>> {
    let taken = format!(
        "2026:03:{:02} {:02}:{:02}:{:02}",
        1 + burst / 1440,
        burst / 60 % 24,
        burst % 60,
        shot / 5,
    );
    let fields = [
        (Tag::DateTimeOriginal, Value::Ascii(vec![taken.into_bytes()])),
        (
            Tag::SubSecTimeOriginal,
            Value::Ascii(vec![format!("{}", shot % 5 * 2).into_bytes()]),
        ),
        (
            Tag::Orientation,
            Value::Short(vec![if burst.is_multiple_of(2) { 1 } else { 6 }]),
        ),
    ]
    .map(|(tag, value)| Field {
        tag,
        ifd_num: In::PRIMARY,
        value,
    });
    let mut writer = exif::experimental::Writer::new();
    fields.iter().for_each(|field| writer.push_field(field));
    let mut tiff = Cursor::new(Vec::new());
    writer.write(&mut tiff, false)?;
    let tiff = tiff.into_inner();

    let mut segment = vec![0xFF, 0xE1];
    segment.extend(u16::try_from(2 + 6 + tiff.len())?.to_be_bytes());
    segment.extend(b"Exif\0\0");
    segment.extend(tiff);
    Ok(segment)
}

/// Runs `work` while sampling this process's resident memory with `ps`; the peak is in KB.
fn watching_memory<T>(work: impl FnOnce() -> T) -> (T, Option<u64>) {
    let pid = std::process::id().to_string();
    let sample = move || -> Option<u64> {
        let output = Command::new("ps").args(["-o", "rss=", "-p", &pid]).output().ok()?;
        String::from_utf8(output.stdout).ok()?.trim().parse().ok()
    };
    let (stop, stopped) = mpsc::channel::<()>();
    std::thread::scope(|scope| {
        let watcher = scope.spawn(move || {
            let mut peak = sample();
            while stopped.recv_timeout(Duration::from_millis(50)) == Err(RecvTimeoutError::Timeout) {
                peak = peak.max(sample());
            }
            peak
        });
        let result = work();
        drop(stop);
        (result, watcher.join().ok().flatten())
    })
}
