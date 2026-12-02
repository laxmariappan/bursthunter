mod common;

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::time::Instant;

use bursthunter_engine::analyze::{self, Analysis, Options};
use bursthunter_engine::fixtures::{self, ExpectedGroup};
use bursthunter_engine::group::{Candidate, Decision, Group, GroupKind, Settings, group};
use bursthunter_engine::scan::scan;
use common::temp_dir;
use image::codecs::jpeg::JpegEncoder;
use image::imageops::FilterType;
use image::{DynamicImage, Rgb, RgbImage};

/// A hash with 32 bits set; flipping its low bits gives hashes at a chosen distance.
const SCENE: u64 = 0x0f0f_0f0f_0f0f_0f0f;
/// Differs from `SCENE` in all 64 bits.
const OTHER: u64 = !SCENE;

fn flipped(bits: u32) -> u64 {
    SCENE ^ ((1u64 << bits) - 1)
}

#[derive(Clone)]
struct Shot {
    path: &'static str,
    at_ms: i64,
    hash: u64,
    content: u64,
    sharpness: f64,
    penalty: f64,
    size: (u32, u32),
    /// Gray level of every cell of the signature.
    look: u8,
}

/// Every shot has its own content unless `content` is overridden.
fn shot(path: &'static str, at_ms: i64, hash: u64) -> Shot {
    let content = path
        .bytes()
        .fold(at_ms as u64, |h, b| h.wrapping_mul(31).wrapping_add(b.into()));
    Shot {
        path,
        at_ms,
        hash,
        content,
        sharpness: 100.0,
        penalty: 0.0,
        size: (4000, 3000),
        look: 100,
    }
}

fn candidate(shot: &Shot) -> Candidate<'static> {
    Candidate {
        rel_path: Path::new(shot.path),
        captured_at_ms: shot.at_ms,
        width: shot.size.0,
        height: shot.size.1,
        phash: format!("{:016x}", shot.hash).parse().unwrap(),
        // Leaked: a few kilobytes per test.
        signature: Box::leak(Box::new(format!("{:02x}", shot.look).repeat(1024).parse().unwrap())),
        content_hash: format!("{:064x}", shot.content).parse().unwrap(),
        sharpness: shot.sharpness,
        exposure_penalty: shot.penalty,
    }
}

fn run_with(shots: &[Shot], settings: &Settings) -> Vec<Group> {
    let candidates: Vec<_> = shots.iter().map(candidate).collect();
    group(&candidates, settings)
}

/// Each group as its kind and the paths of its members.
fn found(shots: &[Shot]) -> Vec<(GroupKind, Vec<&'static str>)> {
    run_with(shots, &Settings::default())
        .iter()
        .map(|g| (g.kind, g.members.iter().map(|m| shots[m.index].path).collect()))
        .collect()
}

fn burst<const N: usize>(paths: [&'static str; N]) -> (GroupKind, Vec<&'static str>) {
    (GroupKind::Burst, paths.to_vec())
}

fn duplicate<const N: usize>(paths: [&'static str; N]) -> (GroupKind, Vec<&'static str>) {
    (GroupKind::Duplicate, paths.to_vec())
}

fn best(shots: &[Shot]) -> &'static str {
    let groups = run_with(shots, &Settings::default());
    assert_eq!(groups.len(), 1, "{groups:?}");
    shots[groups[0].best].path
}

fn analysed(root: &Path) -> (Vec<PathBuf>, Vec<Analysis>) {
    let rel: Vec<PathBuf> = scan(root).unwrap().files.into_iter().map(|f| f.rel_path).collect();
    let full: Vec<PathBuf> = rel.iter().map(|p| root.join(p)).collect();
    let results = analyze::analyze_batch(&full, &Options::default(), |_| {})
        .unwrap()
        .into_iter()
        .map(Result::unwrap)
        .collect();
    (rel, results)
}

#[test]
fn fixtures_are_grouped_and_picked_exactly_as_expected() {
    let tmp = temp_dir();
    let root = tmp.path().join("set");
    let expected = fixtures::generate(&root).unwrap();
    let (paths, results) = analysed(&root);
    // Through JSON, as stored data would be: regrouping needs nothing but this (PRD S3).
    let stored: Vec<Analysis> = serde_json::from_str(&serde_json::to_string(&results).unwrap()).unwrap();
    let candidates: Vec<Candidate> = paths.iter().zip(&stored).map(|(p, a)| Candidate::new(p, a)).collect();

    let settings = Settings::default();
    assert_eq!(settings.burst_gap_secs, expected.burst_gap_secs);
    assert_eq!(settings.similar_threshold, expected.similar_threshold);
    assert_eq!(settings.duplicate_threshold, expected.duplicate_threshold);
    let groups = group(&candidates, &settings);

    let name = |index: usize| paths[index].to_str().unwrap().to_owned();
    let mut actual: Vec<(String, Vec<String>, bool)> = groups
        .iter()
        .map(|g| {
            let members = g.members.iter().map(|m| name(m.index)).collect();
            (name(g.best), members, g.kind == GroupKind::Burst)
        })
        .collect();
    let mut wanted: Vec<(String, Vec<String>, bool)> = expected
        .groups
        .iter()
        .map(|g: &ExpectedGroup| (g.best.clone(), g.members.clone(), g.kind == GroupKind::Burst))
        .collect();
    actual.sort();
    wanted.sort();
    assert_eq!(actual, wanted);

    let grouped: BTreeSet<String> = groups.iter().flat_map(|g| &g.members).map(|m| name(m.index)).collect();
    let singles: Vec<String> = (0..paths.len()).map(name).filter(|p| !grouped.contains(p)).collect();
    assert_eq!(singles, expected.singles);

    for g in &groups {
        for member in &g.members {
            println!("{:?} {}: {:.1}", g.kind, name(member.index), member.score);
            assert!((0.0..=100.0).contains(&member.score));
            assert_eq!(member.decision == Decision::Keep, member.index == g.best);
            if member.index == g.best {
                assert_eq!(member.score, 100.0);
            }
        }
    }
}

#[test]
fn different_content_is_never_grouped() {
    for gap in [0, 500, 2_000, 2_001, 86_400_000] {
        assert_eq!(found(&[shot("a", 0, SCENE), shot("b", gap, OTHER)]), [], "gap {gap}");
    }
}

#[test]
fn the_burst_gap_and_threshold_are_inclusive() {
    let pair = |gap: i64, bits| found(&[shot("a", 10_000, SCENE), shot("b", 10_000 + gap, flipped(bits))]);
    assert_eq!(pair(2_000, 10), [burst(["a", "b"])]);
    assert_eq!(pair(2_001, 10), []);
    assert_eq!(pair(2_000, 11), []);
    assert_eq!(pair(2_001, 5), []);
}

#[test]
fn near_duplicates_are_found_at_any_distance_in_time() {
    let pair = |bits| found(&[shot("a", 0, SCENE), shot("b", 400 * 86_400_000, flipped(bits))]);
    assert_eq!(pair(0), [duplicate(["a", "b"])]);
    assert_eq!(pair(4), [duplicate(["a", "b"])]);
    assert_eq!(pair(5), []);
}

#[test]
fn a_burst_lasts_as_long_as_each_shot_follows_the_one_before() {
    let paths = ["a", "b", "c", "d", "e", "f"];
    let shots: Vec<Shot> = paths.iter().zip(0..).map(|(p, i)| shot(p, i * 1_500, SCENE)).collect();
    assert_eq!(found(&shots), [burst(paths)]);
}

#[test]
fn a_slowly_changing_burst_does_not_drift_away_from_its_first_shot() {
    // Each is 6 bits from the one before; "c" is 12 from "a".
    let shots = [
        shot("a", 0, SCENE),
        shot("b", 500, flipped(6)),
        shot("c", 1_000, flipped(12)),
        shot("d", 1_500, flipped(18)),
    ];
    assert_eq!(found(&shots), [burst(["a", "b"]), burst(["c", "d"])]);
}

#[test]
fn near_duplicates_do_not_chain() {
    // Each is 3 bits from the one before; "c" is 6 from "a".
    let shots = [
        shot("a", 0, SCENE),
        shot("b", 100_000, flipped(3)),
        shot("c", 200_000, flipped(6)),
        shot("d", 300_000, flipped(9)),
    ];
    assert_eq!(found(&shots), [duplicate(["a", "b"]), duplicate(["c", "d"])]);
}

#[test]
fn another_shot_in_between_does_not_split_a_burst() {
    let shots = [
        shot("a1", 0, SCENE),
        shot("b1", 300, OTHER),
        shot("a2", 600, SCENE),
        shot("b2", 900, OTHER),
        shot("a3", 2_600, SCENE),
    ];
    assert_eq!(found(&shots), [burst(["a1", "a2", "a3"]), burst(["b1", "b2"])]);
}

#[test]
fn a_far_off_copy_of_a_burst_shot_joins_the_burst() {
    // "copy" is 12 bits from the first shot of the burst, but only 3 from "b".
    let shots = [
        shot("a", 0, SCENE),
        shot("b", 500, flipped(9)),
        shot("copy", 900_000, flipped(12)),
        // 3 bits from "copy", 6 from "b": an attached copy does not pull in more.
        shot("further", 1_800_000, flipped(15)),
    ];
    assert_eq!(found(&shots), [burst(["a", "b", "copy"])]);
}

#[test]
fn a_copy_taken_before_the_burst_joins_it_too() {
    let shots = [
        shot("early", 0, SCENE),
        shot("a", 900_000, SCENE),
        shot("b", 900_500, SCENE),
    ];
    assert_eq!(found(&shots), [burst(["early", "a", "b"])]);
}

#[test]
fn bursts_that_start_alike_are_one_group() {
    let shots = [
        shot("a1", 0, SCENE),
        shot("a2", 500, SCENE),
        shot("copy1", 900_000, flipped(4)),
        shot("copy2", 900_500, flipped(4)),
        shot("later1", 1_800_000, flipped(8)),
        shot("later2", 1_800_500, flipped(8)),
    ];
    assert_eq!(
        found(&shots),
        [burst(["a1", "a2", "copy1", "copy2"]), burst(["later1", "later2"])]
    );
}

#[test]
fn featureless_pictures_are_only_duplicates_if_their_bytes_match() {
    for hash in [0, u64::MAX, 0b111, !0b111] {
        let mut shots = vec![shot("black", 0, hash), shot("white", 900_000, hash)];
        assert_eq!(found(&shots), [], "{hash:x}");
        shots[1].content = shots[0].content;
        assert_eq!(found(&shots), [duplicate(["black", "white"])], "{hash:x}");
    }
    // Taken together, they are an ordinary burst.
    assert_eq!(found(&[shot("a", 0, 0), shot("b", 500, 0)]), [burst(["a", "b"])]);
}

#[test]
fn scores_are_relative_to_the_keeper_and_include_exposure() {
    let mut shots = [shot("a", 0, SCENE), shot("b", 500, SCENE), shot("c", 1_000, SCENE)];
    shots[0].sharpness = 50.0;
    shots[1].sharpness = 200.0;
    shots[2].sharpness = 240.0;
    shots[2].penalty = 0.5;
    let groups = run_with(&shots, &Settings::default());
    let scores: Vec<f64> = groups[0].members.iter().map(|m| m.score).collect();
    assert_eq!(scores, [25.0, 100.0, 60.0]);
    assert_eq!(groups[0].best, 1);
    let decisions: Vec<Decision> = groups[0].members.iter().map(|m| m.decision).collect();
    assert_eq!(decisions, [Decision::Reject, Decision::Keep, Decision::Reject]);
}

#[test]
fn the_larger_picture_wins_when_scores_are_effectively_equal() {
    let mut shots = [shot("original", 900_000, SCENE), shot("small", 0, SCENE)];
    shots[1].size = (2000, 1500);
    shots[1].sharpness = 104.0;
    assert_eq!(best(&shots), "original");
    let groups = run_with(&shots, &Settings::default());
    assert!(groups[0].members.iter().all(|m| m.score == 100.0));

    // Clearly sharper: size does not save the larger one.
    shots[1].sharpness = 110.0;
    assert_eq!(best(&shots), "small");

    // At equal size the sharper one wins, however small the margin.
    shots[1].size = shots[0].size;
    shots[1].sharpness = 100.1;
    assert_eq!(best(&shots), "small");
}

#[test]
fn ties_go_to_the_earlier_shot_then_the_smaller_path() {
    assert_eq!(best(&[shot("a", 500, SCENE), shot("b", 0, SCENE)]), "b");
    assert_eq!(best(&[shot("b", 0, SCENE), shot("a", 0, SCENE)]), "a");
    // By path components, as the scan sorts them: not by raw text.
    assert_eq!(best(&[shot("a b/x", 0, SCENE), shot("a/x", 0, SCENE)]), "a/x");
}

#[test]
fn unusable_measurements_do_not_break_the_pick() {
    let mut shots = [shot("a", 0, SCENE), shot("b", 500, SCENE), shot("c", 1_000, SCENE)];
    shots[0].sharpness = f64::NAN;
    shots[1].sharpness = f64::INFINITY;
    shots[2].sharpness = 1.0;
    assert_eq!(best(&shots), "c");

    for s in &mut shots {
        s.sharpness = 0.0;
    }
    assert_eq!(best(&shots), "a");
    let groups = run_with(&shots, &Settings::default());
    assert!(groups[0].members.iter().all(|m| m.score == 100.0));
}

#[test]
fn thresholds_are_configurable() {
    let shots = [shot("a", 0, SCENE), shot("b", 5_000, flipped(12))];
    assert!(run_with(&shots, &Settings::default()).is_empty());
    let loose_burst = Settings {
        burst_gap_secs: 5,
        similar_threshold: 12,
        ..Settings::default()
    };
    assert_eq!(run_with(&shots, &loose_burst)[0].kind, GroupKind::Burst);
    let loose_duplicates = Settings {
        duplicate_threshold: 12,
        ..Settings::default()
    };
    assert_eq!(run_with(&shots, &loose_duplicates)[0].kind, GroupKind::Duplicate);
    let extreme = Settings {
        burst_gap_secs: u32::MAX,
        similar_threshold: u32::MAX,
        duplicate_threshold: u32::MAX,
    };
    let far_apart = [shot("a", i64::MIN, SCENE), shot("b", i64::MAX, OTHER)];
    assert_eq!(run_with(&far_apart, &extreme).len(), 1);
}

#[test]
fn nothing_and_singletons_give_no_groups() {
    assert!(group(&[], &Settings::default()).is_empty());
    assert_eq!(found(&[shot("a", 0, SCENE)]), []);
}

/// `count` photos in a library: bursts, far-off copies and unrelated shots with scattered hashes.
fn library(count: usize) -> Vec<Shot> {
    let mut state = 7u64;
    let mut random = move || {
        state = state.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let z = (state ^ (state >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        let z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    };
    let mut hash = 0;
    (0..count)
        .map(|i| {
            if i % 5 < 2 || i % 7 == 0 {
                hash = random();
            }
            let at = (i / 5) as i64 * 60_000 + (i % 5) as i64 * 500;
            let mut s = shot("p", at, hash ^ (1 << (random() % 64)));
            s.sharpness = (random() % 1000) as f64;
            s
        })
        .collect()
}

#[test]
fn each_photo_is_in_at_most_one_group_whatever_the_input_order() {
    let mut shots = library(600);
    // A narrow range of hashes, so that the rules collide often.
    for (i, s) in shots.iter_mut().enumerate() {
        s.hash = flipped((i * 7 % 23) as u32);
        s.content = i as u64;
    }
    let partition = |shots: &[Shot]| {
        let groups = run_with(shots, &Settings::default());
        let mut seen = BTreeSet::new();
        let mut result = BTreeSet::new();
        for g in &groups {
            assert!(g.members.len() >= 2);
            assert_eq!(g.members.iter().filter(|m| m.decision == Decision::Keep).count(), 1);
            assert!(g.members.iter().all(|m| seen.insert(m.index)));
            let ids: Vec<u64> = g.members.iter().map(|m| shots[m.index].content).collect();
            result.insert((ids, shots[g.best].content));
        }
        result
    };
    let forward = partition(&shots);
    shots.reverse();
    shots.rotate_left(123);
    assert_eq!(partition(&shots), forward);
}

#[test]
fn a_large_library_is_grouped_quickly() {
    let shots = library(20_000);
    let candidates: Vec<_> = shots.iter().map(candidate).collect();
    let started = Instant::now();
    let groups = group(&candidates, &Settings::default());
    let elapsed = started.elapsed();
    println!("20000 photos: {} groups in {elapsed:?}", groups.len());
    assert!(!groups.is_empty());
    // Far above what it takes; catches only a change of complexity class.
    assert!(elapsed.as_secs() < 20, "{elapsed:?}");

    // Worst case: nothing resembles anything and everything was "taken" at once.
    let mut unrelated = library(20_000);
    for (i, s) in unrelated.iter_mut().enumerate() {
        s.at_ms = 0;
        s.hash = (i as u64).wrapping_mul(0x9e37_79b9_7f4a_7c15);
    }
    let candidates: Vec<_> = unrelated.iter().map(candidate).collect();
    let strict = Settings {
        similar_threshold: 0,
        duplicate_threshold: 0,
        ..Settings::default()
    };
    let started = Instant::now();
    assert!(group(&candidates, &strict).is_empty());
    println!("20000 unrelated photos at one instant: {:?}", started.elapsed());
    assert!(started.elapsed().as_secs() < 20);
}

/// One backdrop (evenly lit wall, striped floor) with a small subject.
fn room(subject_x: u32) -> DynamicImage {
    DynamicImage::ImageRgb8(RgbImage::from_fn(960, 720, |x, y| {
        let subject = x.abs_diff(subject_x) < 35 && y.abs_diff(430) < 45;
        let level = if subject {
            230
        } else if y > 520 {
            40 + ((x / 120) % 2) as u8 * 50
        } else {
            90 + (x / 8) as u8
        };
        Rgb([level, level, level])
    }))
}

fn save_jpeg(picture: &DynamicImage, path: &Path, quality: u8) {
    let file = std::fs::File::create(path).unwrap();
    picture
        .write_with_encoder(JpegEncoder::new_with_quality(file, quality))
        .unwrap();
}

/// Groups pictures as if each had been taken a day after the one before.
fn days_apart(pictures: &[DynamicImage]) -> Vec<Group> {
    let tmp = temp_dir();
    let names: Vec<PathBuf> = (0..pictures.len()).map(|i| format!("{i}.jpg").into()).collect();
    let analyses: Vec<Analysis> = pictures
        .iter()
        .zip(&names)
        .map(|(picture, name)| {
            let path = tmp.path().join(name);
            save_jpeg(picture, &path, 90);
            analyze::analyze_file(&path, &Options::default()).unwrap()
        })
        .collect();
    let candidates: Vec<Candidate> = names
        .iter()
        .zip(&analyses)
        .zip(0..)
        .map(|((name, analysis), day)| {
            let mut candidate = Candidate::new(name, analysis);
            candidate.captured_at_ms = day * 86_400_000;
            candidate
        })
        .collect();
    group(&candidates, &Settings::default())
}

#[test]
fn a_subject_that_moved_in_front_of_the_same_backdrop_is_not_a_duplicate() {
    assert_eq!(days_apart(&[150, 330, 510, 690, 810].map(room)), []);
    // Even a small step.
    assert_eq!(days_apart(&[330, 390].map(room)), []);
}

#[test]
fn shrunk_and_recompressed_copies_are_still_duplicates() {
    let tmp = temp_dir();
    let original = room(330);
    let path = tmp.path().join("poor.jpg");
    save_jpeg(&original.resize(320, 240, FilterType::CatmullRom), &path, 40);
    let groups = days_apart(&[original, image::open(path).unwrap()]);
    assert_eq!(groups.len(), 1);
    assert_eq!(groups[0].best, 0);
}

#[test]
fn alike_hashes_are_not_enough_for_duplicates() {
    let mut shots = [shot("a", 0, SCENE), shot("b", 900_000, SCENE)];
    shots[1].look = 140;
    assert_eq!(found(&shots), []);
    // Exact copies need no second look.
    shots[1].content = shots[0].content;
    assert_eq!(found(&shots), [duplicate(["a", "b"])]);
    // Within a burst the hash decides, as before.
    assert_eq!(found(&[shots[0].clone(), shot("c", 500, SCENE)]), [burst(["a", "c"])]);
}

#[test]
fn pictures_of_different_shapes_are_not_duplicates() {
    let mut shots = [shot("a", 0, SCENE), shot("b", 900_000, SCENE)];
    for (size, same) in [
        ((3000, 4000), false),
        ((4000, 2250), false),
        ((4000, 2900), false),
        ((2000, 1500), true),
        ((640, 481), true),
    ] {
        shots[1].size = size;
        assert_eq!(!found(&shots).is_empty(), same, "{size:?}");
    }
}

#[test]
fn a_later_burst_is_not_merged_if_it_is_not_all_copies_of_the_keeper() {
    // "b1" starts like "a1", but "b2", of the same burst, is 9 bits from it.
    let mut shots = [
        shot("a1", 0, SCENE),
        shot("a2", 500, SCENE),
        shot("b1", 8_000_000_000, flipped(4)),
        shot("b2", 8_000_000_500, flipped(9)),
    ];
    assert_eq!(found(&shots), [burst(["a1", "a2"]), burst(["b1", "b2"])]);
    // Likewise if only a closer look tells them apart.
    shots[3].hash = flipped(4);
    shots[3].look = 140;
    assert_eq!(found(&shots), [burst(["a1", "a2"]), burst(["b1", "b2"])]);
    shots[3].look = 100;
    assert_eq!(found(&shots), [burst(["a1", "a2", "b1", "b2"])]);
}

#[test]
fn no_duplicate_is_offered_for_rejection_next_to_a_keeper_it_is_unlike() {
    // "b" and "c" are 4 bits from "a", but 8 from each other; "b" is the sharpest.
    let mut shots = [
        shot("a", 0, SCENE),
        shot("b", 100_000, flipped(4)),
        shot("c", 200_000, SCENE ^ 0xf0),
    ];
    shots[1].sharpness = 200.0;
    assert_eq!(found(&shots), [duplicate(["a", "b"])]);
    // The same when the sharp one arrives last and would take over.
    shots[1].at_ms = 300_000;
    assert_eq!(found(&shots), [duplicate(["a", "c"])]);
}
