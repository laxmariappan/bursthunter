//! QA checks for milestone M2, on fake libraries in temporary folders. Nothing here runs `osascript`.
//!
//! The ignored probes state the wanted behaviour and fail while the finding in `docs/QA_REPORT.md` is open:
//! `cargo test --test qa_m2 -- --ignored`

mod common;

use std::collections::{BTreeMap, HashMap};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use bursthunter_engine::analyze::Options;
use bursthunter_engine::fixtures::{self, FakeLibrary};
use bursthunter_engine::photos_source::{AssetTable, read};
use bursthunter_engine::source::{Source, analyze_source};
use bursthunter_engine::thumbs::ThumbCache;
use common::temp_dir;

/// Every entry below `root` with its content and mtime.
fn picture(root: &Path) -> BTreeMap<PathBuf, (Vec<u8>, SystemTime)> {
    let mut found = BTreeMap::new();
    let mut pending = vec![root.to_path_buf()];
    while let Some(dir) = pending.pop() {
        for entry in fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            let meta = fs::symlink_metadata(&path).unwrap();
            let content = if meta.is_file() {
                fs::read(&path).unwrap()
            } else {
                Vec::new()
            };
            if meta.is_dir() {
                pending.push(path.clone());
            }
            found.insert(path, (content, meta.modified().unwrap()));
        }
    }
    found
}

#[test]
fn a_whole_photos_scan_with_thumbnails_leaves_the_library_untouched() {
    let tmp = temp_dir();
    let set = tmp.path().join("set");
    fixtures::generate(&set).unwrap();
    let (library, _) = FakeLibrary::from_fixtures(&tmp.path().join("photos"), AssetTable::Asset, &set).unwrap();
    let cache_dir = tmp.path().join("db-cache");
    let options = Options {
        thumbnails: Some(ThumbCache::open(&tmp.path().join("thumbs"), library.root()).unwrap()),
        ..Options::default()
    };
    let before = picture(library.root());
    let source = Source::Photos {
        library: library.root().to_path_buf(),
        cache_dir: cache_dir.clone(),
    };

    let scanned = analyze_source(&source, &HashMap::new(), &options, |_| {}).unwrap();

    assert!(!scanned.items.is_empty());
    assert!(picture(library.root()) == before, "the library changed");
    assert_eq!(fs::read_dir(cache_dir).unwrap().count(), 0);
}

#[cfg(unix)]
#[test]
#[ignore = "QA M2 probe: open finding"]
fn a_database_folder_that_links_out_of_the_library_is_refused() {
    let tmp = temp_dir();
    let library = FakeLibrary::create(tmp.path(), AssetTable::Asset).unwrap();
    let root = library.root().to_path_buf();
    drop(library);
    let elsewhere = tmp.path().join("elsewhere");
    fs::rename(root.join("database"), &elsewhere).unwrap();
    std::os::unix::fs::symlink(&elsewhere, root.join("database")).unwrap();

    assert!(read(&root, &tmp.path().join("cache")).is_err());
}

#[test]
#[ignore = "QA M2 probe: open finding"]
fn a_database_copy_left_by_a_killed_process_is_swept() {
    let tmp = temp_dir();
    let library = FakeLibrary::create(tmp.path(), AssetTable::Asset).unwrap();
    // The name a process that was killed during `read` leaves behind.
    let stale = tmp.path().join("cache/photos-db-999999999-1-0");
    fs::create_dir_all(&stale).unwrap();
    fs::write(stale.join("Photos.sqlite"), b"personal data").unwrap();

    read(library.root(), &tmp.path().join("cache")).unwrap();

    assert!(!stale.exists());
}
