//! One pipeline for folders and Apple Photos libraries (PRD F2, F6, P3, P7).

mod common;

use std::collections::{BTreeMap, HashMap};
use std::fs;
use std::path::Path;

use bursthunter_engine::analyze::{Analysis, Options};
use bursthunter_engine::fixtures::{self, Expected, FakeAsset, FakeLibrary, TimeSource};
use bursthunter_engine::group::{Candidate, GroupKind, Settings, group};
use bursthunter_engine::photos_source::{AssetTable, FileKind};
use bursthunter_engine::source::{ChangeStamp, Counts, Outcome, Scanned, Source, SourceError, analyze_source};
use bursthunter_engine::thumbs::ThumbCache;
use common::temp_dir;
use rusqlite::Connection;

/// `(best, members, is a burst)`, by fixture name.
type Grouping = Vec<(String, Vec<String>, bool)>;

fn run(source: &Source, previous: &HashMap<String, ChangeStamp>) -> Scanned {
    analyze_source(source, previous, &Options::default(), |_| {}).unwrap()
}

fn analysis(outcome: &Outcome) -> &Analysis {
    match outcome {
        Outcome::Analyzed(analysis) => analysis,
        other => panic!("not analysed: {other:?}"),
    }
}

fn stamps(scanned: &Scanned) -> HashMap<String, ChangeStamp> {
    scanned
        .items
        .iter()
        .map(|r| (r.item.key.clone(), r.item.stamp.clone()))
        .collect()
}

fn analysed_keys(scanned: &Scanned) -> Vec<&str> {
    scanned
        .items
        .iter()
        .filter(|r| matches!(r.outcome, Outcome::Analyzed(_)))
        .map(|r| r.item.key.as_str())
        .collect()
}

fn grouping(scanned: &Scanned, name: impl Fn(&str) -> String) -> Grouping {
    let candidates: Vec<Candidate> = scanned
        .items
        .iter()
        .map(|r| Candidate::new(&r.item.rel_path, analysis(&r.outcome)))
        .collect();
    let key = |index: usize| name(&scanned.items[index].item.key);
    let mut found: Grouping = group(&candidates, &Settings::default())
        .iter()
        .map(|g| {
            let members = g.members.iter().map(|m| key(m.index)).collect();
            (key(g.best), members, g.kind == GroupKind::Burst)
        })
        .collect();
    found.sort();
    found
}

fn wanted(expected: &Expected) -> Grouping {
    let mut wanted: Grouping = expected
        .groups
        .iter()
        .map(|g| (g.best.clone(), g.members.clone(), g.kind == GroupKind::Burst))
        .collect();
    wanted.sort();
    wanted
}

struct Photos {
    tmp: tempfile::TempDir,
    library: FakeLibrary,
    /// UUID to fixture name.
    names: BTreeMap<String, String>,
    expected: Expected,
}

impl Photos {
    fn new(table: AssetTable) -> Self {
        let tmp = temp_dir();
        let folder = tmp.path().join("set");
        let expected = fixtures::generate(&folder).unwrap();
        let (library, names) = FakeLibrary::from_fixtures(&tmp.path().join("photos"), table, &folder).unwrap();
        Self {
            tmp,
            library,
            names,
            expected,
        }
    }

    fn source(&self) -> Source {
        Source::Photos {
            library: self.library.root().to_path_buf(),
            cache_dir: self.tmp.path().join("cache"),
        }
    }

    fn uuid(&self, name: &str) -> String {
        self.names.iter().find(|(_, n)| *n == name).unwrap().0.clone()
    }

    fn sql(&self, sql: &str, uuid: &str) {
        let database = Connection::open(self.library.root().join("database/Photos.sqlite")).unwrap();
        assert_eq!(database.execute(sql, [uuid]).unwrap(), 1);
    }
}

#[test]
fn folder_fixtures_group_as_expected_through_the_pipeline() {
    let tmp = temp_dir();
    let root = tmp.path().join("set");
    let expected = fixtures::generate(&root).unwrap();
    let thumbnails = ThumbCache::open(&tmp.path().join("thumbs"), &root).unwrap();
    let options = Options {
        thumbnails: Some(thumbnails.clone()),
        ..Options::default()
    };

    let mut seen = Vec::new();
    let scanned = analyze_source(&Source::Folder { root: root.clone() }, &HashMap::new(), &options, |p| {
        assert!(p.error.is_none() && p.thumbnail_error.is_none());
        seen.push((p.done, p.total, p.unchanged));
    })
    .unwrap();

    let total = expected.files.len();
    assert_eq!(seen, (0..=total).map(|done| (done, total, 0)).collect::<Vec<_>>());
    assert_eq!(
        scanned.counts,
        Counts {
            total,
            local: total,
            ..Counts::default()
        }
    );
    assert!(scanned.gone.is_empty() && scanned.problems.is_empty());
    for result in &scanned.items {
        let item = &result.item;
        assert_eq!(Path::new(&item.key), item.rel_path);
        assert_eq!(item.path, scanned.root.join(&item.rel_path));
        assert_eq!((item.kind, &item.asset_uuid), (FileKind::Original, &None));
        assert!(thumbnails.get(analysis(&result.outcome).content_hash).is_some());
    }
    assert_eq!(grouping(&scanned, str::to_owned), wanted(&expected));
}

#[test]
fn fake_photos_fixtures_group_exactly_like_the_folder() {
    for table in [AssetTable::Asset, AssetTable::GenericAsset] {
        let photos = Photos::new(table);
        let scanned = run(&photos.source(), &HashMap::new());
        let total = photos.expected.files.len();
        assert_eq!(
            scanned.counts,
            Counts {
                total,
                local: total,
                ..Counts::default()
            }
        );
        for result in &scanned.items {
            let item = &result.item;
            assert_eq!(item.asset_uuid.as_ref(), Some(&item.key));
            assert!(item.rel_path.starts_with("originals"));
            let file = photos
                .expected
                .files
                .iter()
                .find(|f| f.rel_path == photos.names[&item.key])
                .unwrap();
            // The files in the library are new: only the asset knows when a photo without EXIF was taken.
            let found = analysis(&result.outcome);
            assert_eq!(found.captured_at_ms, file.captured_at_ms);
            assert_eq!(found.time_source, TimeSource::Asset);
        }
        assert_eq!(
            grouping(&scanned, |uuid| photos.names[uuid].clone()),
            wanted(&photos.expected)
        );
    }
}

#[test]
fn hidden_trashed_and_missing_photos_are_not_analysed_and_derivatives_stand_in() {
    let photos = Photos::new(AssetTable::Asset);
    let hidden = photos.uuid(&photos.expected.singles[0]);
    photos.sql("UPDATE ZASSET SET ZHIDDEN = 1 WHERE ZUUID = ?1", &hidden);
    photos.library.add_asset(&FakeAsset::photo(900, 0)).unwrap();
    let mut trashed = FakeAsset::photo(901, 0);
    trashed.trashed = true;
    photos.library.add_asset(&trashed).unwrap();
    let small = FakeAsset::photo(902, 1_000);
    photos.library.add_asset(&small).unwrap();
    let bytes = fs::read(photos.tmp.path().join("set").join(&photos.expected.singles[1])).unwrap();
    photos
        .library
        .add_file(&small.derivative("_1_105_c.jpeg"), &bytes)
        .unwrap();

    let scanned = run(&photos.source(), &HashMap::new());
    let fixtures = photos.expected.files.len();
    assert_eq!(
        scanned.counts,
        Counts {
            total: fixtures + 2,
            local: fixtures,
            not_downloaded: 1,
            hidden: 1,
            ..Counts::default()
        }
    );
    assert!(scanned.items.iter().all(|r| r.item.key != hidden));
    let stand_in = scanned.items.iter().find(|r| r.item.key == small.uuid).unwrap();
    assert_eq!(stand_in.item.kind, FileKind::Derivative);
    assert!(stand_in.item.rel_path.starts_with("resources/derivatives"));
    assert_eq!(analysis(&stand_in.outcome).captured_at_ms, 1_000);
}

#[test]
fn a_photos_rescan_analyses_only_what_changed() {
    let photos = Photos::new(AssetTable::Asset);
    let first = run(&photos.source(), &HashMap::new());
    // Through JSON, as the app stores them.
    let stored: HashMap<String, ChangeStamp> =
        serde_json::from_str(&serde_json::to_string(&stamps(&first)).unwrap()).unwrap();
    let second = run(&photos.source(), &stored);
    assert!(analysed_keys(&second).is_empty());
    assert!(second.gone.is_empty());

    let edited = photos.uuid(&photos.expected.singles[0]);
    photos.sql(
        "UPDATE ZASSET SET ZMODIFICATIONDATE = ZMODIFICATIONDATE + 1 WHERE ZUUID = ?1",
        &edited,
    );
    let trashed = photos.uuid(&photos.expected.singles[1]);
    photos.sql("UPDATE ZASSET SET ZTRASHEDSTATE = 1 WHERE ZUUID = ?1", &trashed);
    let third = run(&photos.source(), &stored);
    assert_eq!(analysed_keys(&third), [edited.as_str()]);
    assert_eq!(third.gone, [trashed]);
}

#[test]
fn a_folder_rescan_analyses_only_new_and_changed_files() {
    let tmp = temp_dir();
    let root = tmp.path().join("set");
    let expected = fixtures::generate(&root).unwrap();
    let source = Source::Folder { root: root.clone() };
    let stored = stamps(&run(&source, &HashMap::new()));

    let [changed, removed] = [&expected.singles[0], &expected.singles[1]];
    let mut bytes = fs::read(root.join(changed)).unwrap();
    bytes.push(0);
    fs::write(root.join(changed), &bytes).unwrap();
    fs::remove_file(root.join(removed)).unwrap();
    fs::write(root.join("broken.jpg"), b"not a picture").unwrap();
    fs::write(root.join("phone.heic"), b"\0\0\0\x18ftypheic\0\0\0\0mif1heic").unwrap();

    let mut errors = 0;
    let scanned = analyze_source(&source, &stored, &Options::default(), |p| {
        errors += usize::from(p.error.is_some());
        assert_eq!((p.total, p.unchanged), (3, expected.files.len() - 2));
    })
    .unwrap();
    assert_eq!(errors, 2);
    assert_eq!(analysed_keys(&scanned), [changed.as_str()]);
    assert_eq!(scanned.gone, std::slice::from_ref(removed));
    // The new files are the broken one and the HEIC one, which has no converter here.
    assert_eq!(
        scanned.counts,
        Counts {
            total: expected.files.len() + 1,
            local: expected.files.len() + 1,
            unsupported: 1,
            ..Counts::default()
        }
    );
}

#[cfg(unix)]
#[test]
fn photos_below_an_unreadable_folder_are_not_reported_gone() {
    use std::os::unix::fs::PermissionsExt;

    let tmp = temp_dir();
    let root = tmp.path().join("set");
    fs::create_dir_all(root.join("locked")).unwrap();
    fs::write(root.join("locked/a.jpg"), b"x").unwrap();
    let source = Source::Folder { root: root.clone() };
    let stored = stamps(&run(&source, &HashMap::new()));
    let set = |mode| fs::set_permissions(root.join("locked"), fs::Permissions::from_mode(mode)).unwrap();
    set(0o000);
    let scanned = run(&source, &stored);
    set(0o755);
    assert!(scanned.gone.is_empty(), "{:?}", scanned.gone);
    assert_eq!((scanned.counts.problems, scanned.problems.len()), (1, 1));
}

#[test]
fn thumbnails_are_never_written_into_the_library_being_scanned() {
    let tmp = temp_dir();
    let root = tmp.path().join("set");
    let other = tmp.path().join("other");
    fs::create_dir_all(&root).unwrap();
    fs::create_dir_all(&other).unwrap();
    // A cache opened for another library, but lying inside this one.
    let options = Options {
        thumbnails: Some(ThumbCache::open(&root.join("thumbs"), &other).unwrap()),
        ..Options::default()
    };
    let refused = analyze_source(&Source::Folder { root }, &HashMap::new(), &options, |_| {});
    assert!(
        matches!(refused, Err(SourceError::ThumbnailsInLibrary(_))),
        "{refused:?}"
    );
}
