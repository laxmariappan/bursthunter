mod common;

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use bursthunter_engine::analyze::{self, Options};
use bursthunter_engine::apply::{self, ApplyError, FileError, Reject, UndoError};
use bursthunter_engine::fixtures;
use bursthunter_engine::scan::{REVIEW_DIR, scan};
use common::temp_dir;
use image::{DynamicImage, ImageFormat, Rgb, RgbImage};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use tempfile::TempDir;

struct Library {
    tmp: TempDir,
    root: PathBuf,
}

fn library() -> Library {
    let tmp = temp_dir();
    let root = tmp.path().join("library");
    fs::create_dir(&root).unwrap();
    Library { tmp, root }
}

fn mtime(seed: u64) -> SystemTime {
    UNIX_EPOCH + Duration::new(1_500_000_000 + seed, 123_456_789)
}

fn set_mtime(path: &Path, time: SystemTime) {
    fs::File::options()
        .write(true)
        .open(path)
        .unwrap()
        .set_modified(time)
        .unwrap();
}

fn photo_bytes(seed: u32) -> Vec<u8> {
    let image = DynamicImage::ImageRgb8(RgbImage::from_fn(32, 24, |x, y| {
        Rgb([(x * 7 + seed) as u8, (y * 9) as u8, seed as u8])
    }));
    let mut bytes = std::io::Cursor::new(Vec::new());
    image.write_to(&mut bytes, ImageFormat::Png).unwrap();
    bytes.into_inner()
}

impl Library {
    /// Writes a photo and describes it as the application would after a scan.
    fn photo(&self, rel_path: &str, seed: u32) -> Reject {
        let path = self.root.join(rel_path);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, photo_bytes(seed)).unwrap();
        set_mtime(&path, mtime(u64::from(seed)));
        self.stored(rel_path)
    }

    fn stored(&self, rel_path: &str) -> Reject {
        let analysis = analyze::analyze_file(&self.root.join(rel_path), &Options::default()).unwrap();
        Reject {
            rel_path: rel_path.into(),
            stamp: analysis.stamp,
            content_hash: analysis.content_hash,
        }
    }

    fn three(&self) -> Vec<Reject> {
        vec![
            self.photo("a.png", 1),
            self.photo("trip/b.png", 2),
            self.photo("trip/day 2/c.png", 3),
        ]
    }
}

/// Every file below `root`: relative path to checksum and mtime. Symlinks are listed, not followed.
fn snapshot(root: &Path) -> BTreeMap<String, (String, Option<SystemTime>)> {
    let mut found = BTreeMap::new();
    let mut pending = vec![root.to_path_buf()];
    while let Some(dir) = pending.pop() {
        for entry in fs::read_dir(dir).unwrap() {
            let entry = entry.unwrap();
            let path = entry.path();
            let name = path.strip_prefix(root).unwrap().to_str().unwrap().to_owned();
            let kind = entry.file_type().unwrap();
            if kind.is_dir() {
                pending.push(path);
            } else if kind.is_symlink() {
                found.insert(name, ("symlink".to_owned(), None));
            } else {
                let digest = Sha256::digest(fs::read(&path).unwrap());
                let hex = digest.iter().map(|b| format!("{b:02x}")).collect();
                found.insert(name, (hex, Some(entry.metadata().unwrap().modified().unwrap())));
            }
        }
    }
    found
}

fn review_files(root: &Path) -> Vec<String> {
    snapshot(root)
        .into_keys()
        .filter(|name| name.starts_with(REVIEW_DIR) && !name.ends_with("manifest.json"))
        .collect()
}

fn batch_name(manifest: &Path) -> String {
    manifest
        .parent()
        .unwrap()
        .file_name()
        .unwrap()
        .to_str()
        .unwrap()
        .to_owned()
}

fn paths(list: &[PathBuf]) -> Vec<&str> {
    list.iter().map(|p| p.to_str().unwrap()).collect()
}

fn conflicts(outcome: Result<apply::UndoReport, UndoError>) -> Vec<(String, FileError)> {
    match outcome {
        Err(UndoError::Conflicts(list)) => list
            .into_iter()
            .map(|f| (f.rel_path.to_str().unwrap().to_owned(), f.error))
            .collect(),
        other => panic!("expected conflicts, got {other:?}"),
    }
}

#[test]
fn apply_then_undo_leaves_every_file_byte_identical() {
    let tmp = temp_dir();
    let root = tmp.path().join("set");
    let expected = fixtures::generate(&root).unwrap();
    let report = scan(&root).unwrap();
    // Every second photo is a reject.
    let rejects: Vec<Reject> = report
        .files
        .iter()
        .step_by(2)
        .map(|file| {
            let analysis = analyze::analyze_file(&root.join(&file.rel_path), &Options::default()).unwrap();
            Reject {
                rel_path: file.rel_path.clone(),
                stamp: file.stamp(),
                content_hash: analysis.content_hash,
            }
        })
        .collect();
    assert!(rejects.len() > 10 && !expected.files.is_empty());
    let before = snapshot(&root);
    let bytes: u64 = rejects.iter().map(|r| r.stamp.size).sum();

    let applied = apply::apply(&root, &rejects).unwrap();

    assert!(applied.failed.is_empty(), "{:?}", applied.failed);
    assert_eq!(applied.moved.len(), rejects.len());
    assert_eq!(applied.bytes_moved, bytes);
    let manifest = applied.manifest_path.unwrap();
    let batch = batch_name(&manifest);
    let during = snapshot(&root);
    for reject in &rejects {
        let from = reject.rel_path.to_str().unwrap();
        assert!(!during.contains_key(from), "{from}");
        // Same relative path, same bytes, same mtime.
        assert_eq!(during[&format!("{REVIEW_DIR}/{batch}/{from}")], before[from]);
    }
    assert_eq!(during.len(), before.len() + 1);
    assert_eq!(scan(&root).unwrap().files.len(), report.files.len() - rejects.len());

    let listed: Value = serde_json::from_slice(&fs::read(&manifest).unwrap()).unwrap();
    assert_eq!(listed["version"], 1);
    assert_eq!(listed["batch"], batch.as_str());
    let first = &listed["files"][0];
    let from = rejects[0].rel_path.to_str().unwrap();
    assert_eq!(first["from"], from);
    assert_eq!(first["to"], format!("{REVIEW_DIR}/{batch}/{from}"));
    assert_eq!(first["size"], rejects[0].stamp.size);
    assert_eq!(first["sha256"], before[from].0.as_str());

    let undone = apply::undo(&root, &manifest).unwrap();

    assert!(undone.failed.is_empty() && undone.missing.is_empty() && undone.in_place.is_empty());
    assert_eq!(undone.restored.len(), rejects.len());
    assert_eq!(undone.bytes_restored, bytes);
    let mut after = snapshot(&root);
    // The manifest stays.
    assert!(after.remove(&format!("{REVIEW_DIR}/{batch}/manifest.json")).is_some());
    assert_eq!(after, before);

    // Undoing again has nothing left to do.
    let again = apply::undo(&root, &manifest).unwrap();
    assert!(again.restored.is_empty() && again.failed.is_empty() && again.missing.is_empty());
    assert_eq!(again.in_place.len(), rejects.len());
}

#[test]
fn each_batch_gets_its_own_folder() {
    let lib = library();
    let mut manifests: Vec<PathBuf> = (0..4)
        .map(|i| {
            // The same relative path every time.
            let reject = lib.photo("a.png", i);
            apply::apply(&lib.root, &[reject]).unwrap().manifest_path.unwrap()
        })
        .collect();
    assert_eq!(review_files(&lib.root).len(), 4);
    manifests.sort();
    manifests.dedup();
    assert_eq!(manifests.len(), 4);
}

#[test]
fn nothing_to_move_creates_nothing() {
    let lib = library();
    let mut gone = lib.photo("a.png", 1);
    fs::remove_file(lib.root.join("a.png")).unwrap();

    let empty = apply::apply(&lib.root, &[]).unwrap();
    let missing = apply::apply(&lib.root, std::slice::from_ref(&gone)).unwrap();
    gone.rel_path = "no/such/b.png".into();
    let no_folder = apply::apply(&lib.root, &[gone]).unwrap();

    assert!(empty.manifest_path.is_none() && empty.failed.is_empty());
    for report in [missing, no_folder] {
        assert!(report.manifest_path.is_none() && report.moved.is_empty());
        assert!(matches!(report.failed[0].error, FileError::Missing), "{report:?}");
    }
    assert!(!lib.root.join(REVIEW_DIR).exists());
}

#[test]
fn paths_that_could_reach_elsewhere_are_refused() {
    let lib = library();
    let good = lib.photo("a.png", 1);
    let outside = lib.tmp.path().join("outside.png");
    fs::write(&outside, photo_bytes(1)).unwrap();
    set_mtime(&outside, mtime(1));
    let before = snapshot(lib.tmp.path());

    let bad = [
        "../outside.png",
        "trip/../../outside.png",
        outside.to_str().unwrap(),
        "",
        ".",
        "./a.png",
        ".hidden/a.png",
        "trip/.a.png",
        "_bursthunter_review/x/a.png",
        "trip/_BurstHunter_Review/a.png",
        "Some.photoslibrary/originals/a.png",
        "notes.txt",
        "a",
    ];
    let rejects: Vec<Reject> = bad
        .iter()
        .map(|path| Reject {
            rel_path: path.into(),
            ..good.clone()
        })
        .collect();

    let report = apply::apply(&lib.root, &rejects).unwrap();

    assert_eq!(report.failed.len(), bad.len());
    for failure in &report.failed {
        assert!(matches!(failure.error, FileError::UnsafePath(_)), "{failure:?}");
    }
    assert!(report.manifest_path.is_none());
    assert_eq!(snapshot(lib.tmp.path()), before);
}

#[cfg(unix)]
#[test]
fn symlinks_are_never_moved_or_followed() {
    use std::os::unix::fs::symlink;
    let lib = library();
    let elsewhere = lib.tmp.path().join("elsewhere");
    fs::create_dir(&elsewhere).unwrap();
    let real = lib.photo("real.png", 1);
    fs::copy(lib.root.join("real.png"), elsewhere.join("far.png")).unwrap();
    set_mtime(&elsewhere.join("far.png"), mtime(1));
    symlink(&elsewhere, lib.root.join("linked")).unwrap();
    symlink(elsewhere.join("far.png"), lib.root.join("file-link.png")).unwrap();
    symlink(lib.root.join("real.png"), lib.root.join("inner-link.png")).unwrap();
    let before = snapshot(lib.tmp.path());

    let rejects: Vec<Reject> = ["linked/far.png", "file-link.png", "inner-link.png"]
        .iter()
        .map(|path| Reject {
            rel_path: path.into(),
            ..real.clone()
        })
        .collect();
    let report = apply::apply(&lib.root, &rejects).unwrap();

    assert_eq!(report.failed.len(), 3);
    for failure in &report.failed {
        assert!(matches!(failure.error, FileError::NotRegular), "{failure:?}");
    }
    assert_eq!(snapshot(lib.tmp.path()), before);
}

#[cfg(unix)]
#[test]
fn a_review_folder_that_is_a_symlink_is_refused() {
    let lib = library();
    let rejects = lib.three();
    let elsewhere = lib.tmp.path().join("elsewhere");
    fs::create_dir(&elsewhere).unwrap();
    std::os::unix::fs::symlink(&elsewhere, lib.root.join(REVIEW_DIR)).unwrap();
    let before = snapshot(lib.tmp.path());

    let outcome = apply::apply(&lib.root, &rejects);

    assert!(matches!(outcome, Err(ApplyError::Review { .. })), "{outcome:?}");
    assert_eq!(snapshot(lib.tmp.path()), before);
}

#[test]
fn photos_libraries_and_review_folders_are_never_operated_on() {
    let tmp = temp_dir();
    for name in [
        "X.photoslibrary",
        "X.photoslibrary/originals",
        "lib/_bursthunter_review/b",
    ] {
        let root = tmp.path().join(name);
        fs::create_dir_all(&root).unwrap();
        fs::write(root.join("a.png"), photo_bytes(1)).unwrap();
        let analysis = analyze::analyze_file(&root.join("a.png"), &Options::default()).unwrap();
        let reject = Reject {
            rel_path: "a.png".into(),
            stamp: analysis.stamp,
            content_hash: analysis.content_hash,
        };

        let applied = apply::apply(&root, &[reject]);
        let undone = apply::undo(&root, &root.join("_bursthunter_review/b/manifest.json"));

        assert!(matches!(applied, Err(ApplyError::Forbidden { .. })), "{applied:?}");
        assert!(matches!(undone, Err(UndoError::Forbidden { .. })), "{undone:?}");
        assert!(root.join("a.png").exists() && !root.join(REVIEW_DIR).exists());
    }
}

#[test]
fn a_file_that_changed_since_the_scan_is_left_alone() {
    let lib = library();
    let rejects = vec![
        lib.photo("grown.png", 1),
        lib.photo("touched.png", 2),
        lib.photo("rewritten.png", 3),
        lib.photo("same.png", 4),
    ];
    let grown = lib.root.join("grown.png");
    let mut bytes = fs::read(&grown).unwrap();
    bytes.push(0);
    fs::write(&grown, bytes).unwrap();
    set_mtime(&grown, mtime(1));
    set_mtime(&lib.root.join("touched.png"), mtime(99));
    // Same size, same mtime, other bytes.
    let rewritten = lib.root.join("rewritten.png");
    let mut bytes = fs::read(&rewritten).unwrap();
    *bytes.last_mut().unwrap() ^= 1;
    fs::write(&rewritten, bytes).unwrap();
    set_mtime(&rewritten, mtime(3));

    let report = apply::apply(&lib.root, &rejects).unwrap();

    assert_eq!(paths(&report.moved), ["same.png"]);
    let failed: Vec<_> = report.failed.iter().map(|f| f.rel_path.to_str().unwrap()).collect();
    assert_eq!(failed, ["grown.png", "touched.png", "rewritten.png"]);
    assert!(report.failed.iter().all(|f| matches!(f.error, FileError::Changed)));
    for name in failed {
        assert!(lib.root.join(name).exists());
    }
}

#[test]
fn a_photo_listed_twice_moves_once() {
    let lib = library();
    let reject = lib.photo("a.png", 1);

    let report = apply::apply(&lib.root, &[reject.clone(), reject]).unwrap();

    assert_eq!(report.moved.len(), 1);
    assert!(matches!(report.failed[0].error, FileError::Duplicate));
    let undone = apply::undo(&lib.root, &report.manifest_path.unwrap()).unwrap();
    assert_eq!(undone.restored.len(), 1);
}

#[cfg(unix)]
#[test]
fn one_file_that_cannot_move_does_not_stop_the_others() {
    use std::os::unix::fs::PermissionsExt;
    let lib = library();
    let rejects = vec![
        lib.photo("a.png", 1),
        lib.photo("locked/b.png", 2),
        lib.photo("c.png", 3),
    ];
    let before = snapshot(&lib.root);
    let locked = lib.root.join("locked");
    fs::set_permissions(&locked, fs::Permissions::from_mode(0o555)).unwrap();

    let report = apply::apply(&lib.root, &rejects);
    fs::set_permissions(&locked, fs::Permissions::from_mode(0o755)).unwrap();
    let report = report.unwrap();

    assert_eq!(paths(&report.moved), ["a.png", "c.png"]);
    assert_eq!(report.bytes_moved, rejects[0].stamp.size + rejects[2].stamp.size);
    assert_eq!(report.failed.len(), 1);
    assert!(matches!(report.failed[0].error, FileError::Io(_)), "{report:?}");

    let manifest = report.manifest_path.unwrap();
    let undone = apply::undo(&lib.root, &manifest).unwrap();
    assert_eq!(paths(&undone.restored), ["a.png", "c.png"]);
    assert_eq!(paths(&undone.in_place), ["locked/b.png"]);
    let mut after = snapshot(&lib.root);
    after.retain(|name, _| !name.ends_with("manifest.json"));
    assert_eq!(after, before);
}

fn applied(lib: &Library) -> PathBuf {
    let report = apply::apply(&lib.root, &lib.three()).unwrap();
    assert!(report.failed.is_empty());
    report.manifest_path.unwrap()
}

#[test]
fn undo_refuses_and_lists_every_conflict_before_moving_anything() {
    let lib = library();
    let manifest = applied(&lib);
    fs::write(lib.root.join("a.png"), b"a new photo with the old name").unwrap();
    fs::create_dir(lib.root.join("trip/b.png")).unwrap();
    let before = snapshot(&lib.root);

    let found = conflicts(apply::undo(&lib.root, &manifest));

    let names: Vec<&str> = found.iter().map(|(name, _)| name.as_str()).collect();
    assert_eq!(names, ["a.png", "trip/b.png"]);
    assert!(found.iter().all(|(_, e)| matches!(e, FileError::Exists)), "{found:?}");
    assert_eq!(snapshot(&lib.root), before);
    let message = apply::undo(&lib.root, &manifest).unwrap_err().to_string();
    assert!(message.contains("a.png") && message.contains("trip/b.png"), "{message}");

    fs::remove_file(lib.root.join("a.png")).unwrap();
    fs::remove_dir(lib.root.join("trip/b.png")).unwrap();
    assert_eq!(apply::undo(&lib.root, &manifest).unwrap().restored.len(), 3);
}

#[cfg(unix)]
#[test]
fn a_manifest_is_only_gone_when_that_can_be_told() {
    use std::os::unix::fs::{PermissionsExt, symlink};

    let lib = library();
    let manifest = applied(&lib);
    let batch = manifest.parent().unwrap();
    let review = batch.parent().unwrap();
    let gone = || apply::manifest_gone(&lib.root, &manifest);
    assert!(!gone().unwrap());
    fs::write(&manifest, b"broken").unwrap();
    assert!(!gone().unwrap(), "unusable is not gone");

    // Cannot be told: no permission, a link in the way, or no library.
    fs::set_permissions(review, fs::Permissions::from_mode(0o000)).unwrap();
    let denied = gone();
    fs::set_permissions(review, fs::Permissions::from_mode(0o755)).unwrap();
    assert!(denied.is_err());
    let aside = lib.tmp.path().join("aside");
    fs::rename(review, &aside).unwrap();
    symlink(lib.tmp.path().join("unplugged"), review).unwrap();
    assert!(gone().is_err());
    fs::remove_file(review).unwrap();
    let away = lib.tmp.path().join("away");
    fs::rename(&lib.root, &away).unwrap();
    assert!(gone().is_err());
    fs::rename(&away, &lib.root).unwrap();

    // Gone: the review folder, the batch folder, or the manifest alone.
    assert!(gone().unwrap());
    fs::rename(&aside, review).unwrap();
    fs::remove_file(&manifest).unwrap();
    assert!(gone().unwrap());
    fs::remove_dir_all(batch).unwrap();
    assert!(gone().unwrap());

    let elsewhere = lib.tmp.path().join("manifest.json");
    assert!(apply::manifest_gone(&lib.root, &elsewhere).is_err());
}

#[cfg(unix)]
#[test]
fn undo_does_not_follow_symlinks() {
    use std::os::unix::fs::symlink;
    let lib = library();
    let manifest = applied(&lib);
    let batch = batch_name(&manifest);
    let elsewhere = lib.tmp.path().join("elsewhere");
    fs::create_dir(&elsewhere).unwrap();
    // A dangling link where a photo should return to.
    symlink(elsewhere.join("nothing.png"), lib.root.join("a.png")).unwrap();
    // The original folder replaced by a link out of the library.
    fs::rename(lib.root.join("trip"), lib.tmp.path().join("trip-aside")).unwrap();
    symlink(&elsewhere, lib.root.join("trip")).unwrap();
    let before = snapshot(lib.tmp.path());

    let found = conflicts(apply::undo(&lib.root, &manifest));

    assert_eq!(found.len(), 3, "{found:?}");
    assert_eq!(snapshot(lib.tmp.path()), before);

    // A file in the review folder replaced by a link.
    fs::remove_file(lib.root.join("a.png")).unwrap();
    fs::remove_file(lib.root.join("trip")).unwrap();
    let moved = lib.root.join(REVIEW_DIR).join(&batch).join("a.png");
    fs::rename(&moved, elsewhere.join("a.png")).unwrap();
    symlink(elsewhere.join("a.png"), &moved).unwrap();
    let found = conflicts(apply::undo(&lib.root, &manifest));
    assert!(
        matches!(found.as_slice(), [(name, FileError::NotRegular)] if name == "a.png"),
        "{found:?}"
    );
}

#[test]
fn undo_refuses_to_restore_a_review_file_that_was_changed() {
    let lib = library();
    let manifest = applied(&lib);
    let moved = manifest.parent().unwrap().join("trip/b.png");
    fs::write(&moved, b"edited").unwrap();

    let found = conflicts(apply::undo(&lib.root, &manifest));

    assert!(
        matches!(found.as_slice(), [(name, FileError::Changed)] if name == "trip/b.png"),
        "{found:?}"
    );
    assert_eq!(review_files(&lib.root).len(), 3);
}

#[test]
fn undo_restores_the_rest_when_the_user_removed_some_rejects() {
    let lib = library();
    let manifest = applied(&lib);
    let batch = manifest.parent().unwrap();
    // As after reviewing in Finder: one reject thrown away, and the emptied folders with it.
    fs::remove_file(batch.join("a.png")).unwrap();
    fs::remove_dir_all(lib.root.join("trip")).unwrap();

    let report = apply::undo(&lib.root, &manifest).unwrap();

    assert_eq!(paths(&report.missing), ["a.png"]);
    assert_eq!(paths(&report.restored), ["trip/b.png", "trip/day 2/c.png"]);
    assert_eq!(fs::read(lib.root.join("trip/day 2/c.png")).unwrap(), photo_bytes(3));
}

#[test]
fn undo_distrusts_the_manifest() {
    let lib = library();
    let manifest = applied(&lib);
    let batch = batch_name(&manifest);
    let good: Value = serde_json::from_slice(&fs::read(&manifest).unwrap()).unwrap();
    let outside = lib.tmp.path().join("outside.png");
    fs::write(&outside, photo_bytes(9)).unwrap();
    let before = snapshot(lib.tmp.path());

    let tamper = |change: &dyn Fn(&mut Value)| {
        let mut value = good.clone();
        change(&mut value);
        serde_json::to_vec(&value).unwrap()
    };
    let entry = |from: &str, to: String| {
        tamper(&|v| {
            v["files"][0]["from"] = json!(from);
            v["files"][0]["to"] = json!(to);
        })
    };
    let inside = |from: &str| entry(from, format!("{REVIEW_DIR}/{batch}/{from}"));
    let cases: Vec<Vec<u8>> = vec![
        b"not json".to_vec(),
        Vec::new(),
        tamper(&|v| v["version"] = json!(2)),
        tamper(&|v| v["batch"] = json!("another")),
        tamper(&|v| v["extra"] = json!(true)),
        tamper(&|v| v["files"][0]["sha256"] = json!("abc")),
        tamper(&|v| {
            let first = v["files"][0].clone();
            v["files"].as_array_mut().unwrap().push(first);
        }),
        inside("../outside.png"),
        inside("../../../outside.png"),
        inside(outside.to_str().unwrap()),
        inside("trip//b.png"),
        inside(".a.png"),
        inside("x.photoslibrary/a.png"),
        inside("manifest.json"),
        entry("a.png", "../outside.png".to_owned()),
        entry("a.png", outside.to_str().unwrap().to_owned()),
        entry("a.png", "trip/b.png".to_owned()),
        entry("a.png", format!("{REVIEW_DIR}/{batch}/trip/b.png")),
        entry("a.png", format!("{REVIEW_DIR}/other/a.png")),
    ];
    for (number, content) in cases.iter().enumerate() {
        fs::write(&manifest, content).unwrap();
        let outcome = apply::undo(&lib.root, &manifest);
        assert!(
            matches!(outcome, Err(UndoError::Manifest { .. })),
            "{number}: {outcome:?}"
        );
        let mut now = snapshot(lib.tmp.path());
        let name = format!("library/{REVIEW_DIR}/{batch}/manifest.json");
        now.insert(name.clone(), before[&name].clone());
        assert_eq!(now, before, "{number}");
    }
}

#[test]
fn undo_only_reads_manifests_from_this_librarys_review_folder() {
    let lib = library();
    let manifest = applied(&lib);
    let batch = manifest.parent().unwrap();
    let other = library();
    let copy = lib.tmp.path().join("manifest.json");
    fs::copy(&manifest, &copy).unwrap();
    fs::copy(&manifest, lib.root.join("manifest.json")).unwrap();
    fs::copy(&manifest, batch.join("other.json")).unwrap();
    let before = snapshot(lib.tmp.path());

    for (root, path) in [
        (&lib.root, copy),
        (&lib.root, lib.root.join("manifest.json")),
        (&lib.root, batch.join("other.json")),
        (&lib.root, batch.join("missing/manifest.json")),
        (&other.root, manifest.clone()),
    ] {
        let outcome = apply::undo(root, &path);
        assert!(
            matches!(outcome, Err(UndoError::Manifest { .. })),
            "{path:?}: {outcome:?}"
        );
    }
    assert_eq!(snapshot(lib.tmp.path()), before);
}

#[cfg(unix)]
#[test]
fn undo_refuses_a_manifest_or_batch_reached_through_a_symlink() {
    use std::os::unix::fs::symlink;
    let lib = library();
    let manifest = applied(&lib);
    let aside = lib.tmp.path().join("manifest.json");
    fs::rename(&manifest, &aside).unwrap();
    symlink(&aside, &manifest).unwrap();
    let outcome = apply::undo(&lib.root, &manifest);
    assert!(matches!(outcome, Err(UndoError::Manifest { .. })), "{outcome:?}");

    fs::remove_file(&manifest).unwrap();
    fs::rename(&aside, &manifest).unwrap();
    let review = lib.root.join(REVIEW_DIR);
    fs::rename(&review, lib.tmp.path().join("review")).unwrap();
    symlink(lib.tmp.path().join("review"), &review).unwrap();
    let outcome = apply::undo(&lib.root, &manifest);
    assert!(matches!(outcome, Err(UndoError::Manifest { .. })), "{outcome:?}");
    assert!(!lib.root.join("a.png").exists());
}

/// A disk image mounted at a folder, detached when dropped.
#[cfg(target_os = "macos")]
struct ExFat(PathBuf);

#[cfg(target_os = "macos")]
impl ExFat {
    fn mount(image: &Path, at: &Path, size: &str) -> Self {
        let hdiutil = |args: &[&str], paths: &[&Path]| {
            let output = std::process::Command::new("/usr/bin/hdiutil")
                .args(args)
                .args(paths)
                .output()
                .unwrap();
            assert!(output.status.success(), "{output:?}");
        };
        hdiutil(
            &["create", "-size", size, "-fs", "ExFAT", "-volname", "BHTEST"],
            &[image],
        );
        fs::create_dir_all(at).unwrap();
        hdiutil(&["attach", "-nobrowse", "-mountpoint"], &[at, image]);
        Self(at.to_path_buf())
    }
}

#[cfg(target_os = "macos")]
impl Drop for ExFat {
    fn drop(&mut self) {
        let _ = std::process::Command::new("/usr/bin/hdiutil")
            .arg("detach")
            .arg(&self.0)
            .output();
    }
}

/// Real file systems without exclusive rename or hard links, and a real device boundary.
#[cfg(target_os = "macos")]
#[test]
#[ignore = "mounts disk images; run with --ignored"]
fn round_trips_on_exfat_and_across_devices() {
    for card_is_the_library in [true, false] {
        let lib = library();
        let card = lib.root.join("card");
        let _mounted = ExFat::mount(&lib.tmp.path().join("card.dmg"), &card, "20m");
        let root = if card_is_the_library { &card } else { &lib.root };
        let prefix = if card_is_the_library { "" } else { "card/" };
        let path = root.join(format!("{prefix}trip/a.png"));
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, photo_bytes(1)).unwrap();
        set_mtime(&path, mtime(1));
        let analysis = analyze::analyze_file(&path, &Options::default()).unwrap();
        let reject = Reject {
            rel_path: format!("{prefix}trip/a.png").into(),
            stamp: analysis.stamp,
            content_hash: analysis.content_hash,
        };

        let applied = apply::apply(root, std::slice::from_ref(&reject)).unwrap();
        assert!(applied.failed.is_empty(), "{:?}", applied.failed);
        let manifest = applied.manifest_path.unwrap();
        let moved = manifest.parent().unwrap().join(&reject.rel_path);
        assert!(!path.exists());
        assert_eq!(fs::read(&moved).unwrap(), photo_bytes(1));

        // Something new at the original path is not replaced.
        fs::write(&path, b"newcomer").unwrap();
        assert_eq!(conflicts(apply::undo(root, &manifest)).len(), 1);
        assert_eq!(fs::read(&path).unwrap(), b"newcomer");
        fs::remove_file(&path).unwrap();

        let undone = apply::undo(root, &manifest).unwrap();
        assert_eq!(undone.restored.len(), 1, "{:?}", undone.failed);
        assert!(!moved.exists());
        let restored = analyze::analyze_file(&path, &Options::default()).unwrap();
        assert_eq!(restored.content_hash, reject.content_hash);
        assert_eq!(restored.stamp, reject.stamp);
    }
}

/// A batch folder named like a Photos library: nothing may be moved out of it.
#[test]
fn undo_refuses_a_batch_folder_named_like_a_photos_library() {
    let lib = library();
    let manifest = applied(&lib);
    let old = batch_name(&manifest);
    let batch = manifest.parent().unwrap();
    let renamed = batch.with_file_name("X.photoslibrary");
    fs::rename(batch, &renamed).unwrap();
    let manifest = renamed.join("manifest.json");
    let text = fs::read_to_string(&manifest).unwrap().replace(&old, "X.photoslibrary");
    fs::write(&manifest, text).unwrap();
    let before = snapshot(&lib.root);

    let outcome = apply::undo(&lib.root, &manifest);

    assert!(matches!(outcome, Err(UndoError::Manifest { .. })), "{outcome:?}");
    assert_eq!(snapshot(&lib.root), before);
}

const CHILD_LIBRARY: &str = "BH_TEST_UNDO_LIBRARY";
const CHILD_MANIFEST: &str = "BH_TEST_UNDO_MANIFEST";

/// Kills a process in the middle of an undo, then undoes again: with exFAT as the library, and with it mounted
/// inside the library, where moving back means copying. The kill may leave an original path empty, but only
/// together with the claim note for that name, and the second undo must bring the photo back whole.
#[cfg(target_os = "macos")]
#[test]
#[ignore = "mounts disk images and kills a child process; run with --ignored"]
fn an_undo_killed_on_exfat_can_be_run_again() {
    if let (Some(root), Some(manifest)) = (std::env::var_os(CHILD_LIBRARY), std::env::var_os(CHILD_MANIFEST)) {
        apply::undo(Path::new(&root), Path::new(&manifest)).unwrap();
        return;
    }
    for card_is_the_library in [true, false] {
        killed_undo(card_is_the_library);
    }
}

#[cfg(target_os = "macos")]
fn sha256_hex(bytes: &[u8]) -> String {
    Sha256::digest(bytes).iter().map(|b| format!("{b:02x}")).collect()
}

#[cfg(target_os = "macos")]
fn killed_undo(card_is_the_library: bool) {
    let tmp = temp_dir();
    let library = tmp.path().join("library");
    let card = library.join("card");
    let _mounted = ExFat::mount(&tmp.path().join("card.dmg"), &card, "300m");
    let root = if card_is_the_library { &card } else { &library };
    let prefix = if card_is_the_library { "" } else { "card/" };
    let content = |name: &str| vec![name.as_bytes()[0]; 80 * 1024 * 1024];
    let names = ["a.jpg", "b.jpg"];
    let in_library = |name: &str| format!("{prefix}{name}");
    let rejects: Vec<Reject> = names
        .iter()
        .map(|name| {
            // `apply` only needs size, mtime and bytes: these are not decodable pictures.
            let path = card.join(name);
            fs::write(&path, content(name)).unwrap();
            let digest = sha256_hex(&content(name));
            let rel_path = PathBuf::from(in_library(name));
            let found = scan(root).unwrap().files;
            Reject {
                stamp: found.iter().find(|f| f.rel_path == rel_path).unwrap().stamp(),
                rel_path,
                content_hash: digest.parse().unwrap(),
            }
        })
        .collect();
    let report = apply::apply(root, &rejects).unwrap();
    assert!(report.failed.is_empty(), "{:?}", report.failed);
    let manifest = report.manifest_path.unwrap();
    let before = fs::read_dir(&card).unwrap().count();

    let mut child = std::process::Command::new(std::env::current_exe().unwrap())
        .args(["an_undo_killed_on_exfat_can_be_run_again", "--exact", "--ignored"])
        .env(CHILD_LIBRARY, root)
        .env(CHILD_MANIFEST, &manifest)
        .spawn()
        .unwrap();
    let started = std::time::Instant::now();
    // Something new, under whatever name, appears as soon as the first photo starts to move back.
    while fs::read_dir(&card).unwrap().count() == before {
        assert!(started.elapsed() < Duration::from_secs(60), "undo never started");
        std::thread::sleep(Duration::from_millis(1));
    }
    child.kill().unwrap();
    child.wait().unwrap();
    for entry in fs::read_dir(&card).unwrap().map(Result::unwrap) {
        let bytes = entry.metadata().unwrap().len();
        println!("after the kill: {:?}, {bytes} bytes", entry.file_name());
    }

    for name in names {
        if let Ok(found) = fs::read(card.join(name))
            && found != content(name)
        {
            assert!(found.is_empty(), "{name}: a partial file of {} bytes", found.len());
            // The note is named after the file it claims.
            let claim = format!(".bursthunter-claim-{}", &sha256_hex(name.as_bytes())[..16]);
            assert!(
                card.join(claim).is_file(),
                "{name}: an empty file without its claim note"
            );
        }
    }
    let again = apply::undo(root, &manifest).unwrap();
    assert!(again.failed.is_empty() && again.missing.is_empty(), "{again:?}");
    for name in names {
        assert!(fs::read(card.join(name)).unwrap() == content(name), "{name}");
    }
    let hidden: Vec<_> = fs::read_dir(&card)
        .unwrap()
        .map(|e| e.unwrap().file_name())
        .filter(|n| n.to_string_lossy().starts_with(".bursthunter"))
        .collect();
    assert!(hidden.is_empty(), "{hidden:?}");
}

#[test]
fn the_batch_is_announced_before_anything_moves() {
    let lib = library();
    let rejects = lib.three();
    let before = snapshot(&lib.root);
    let mut announced = None;

    let report = apply::apply_recorded(&lib.root, &rejects, |manifest| {
        let mut now = snapshot(&lib.root);
        now.retain(|name, _| !name.ends_with("manifest.json"));
        assert_eq!(now, before);
        assert!(manifest.is_file());
        announced = Some(manifest.to_path_buf());
        Ok(())
    })
    .unwrap();

    assert_eq!(report.manifest_path, announced);
    assert_eq!(report.moved.len(), 3);
}

#[test]
fn nothing_moves_if_the_batch_cannot_be_recorded() {
    let lib = library();
    let rejects = lib.three();
    let before = snapshot(&lib.root);

    let outcome = apply::apply_recorded(&lib.root, &rejects, |_| Err(std::io::Error::other("database is gone")));

    let Err(ApplyError::NotRecorded { path, .. }) = outcome else {
        panic!("{outcome:?}");
    };
    assert_eq!(apply::undo(&lib.root, &path).unwrap().in_place.len(), 3);
    let mut now = snapshot(&lib.root);
    now.retain(|name, _| !name.ends_with("manifest.json"));
    assert_eq!(now, before);
}

#[test]
fn moved_tells_which_photos_of_a_batch_have_left() {
    let library = library();
    let rejects = [
        library.photo("a.png", 1),
        library.photo("sub/b.png", 2),
        library.photo("c.png", 3),
        library.photo("d.png", 4),
    ];
    let report = apply::apply(&library.root, &rejects).unwrap();
    let manifest = report.manifest_path.unwrap();
    let batch = manifest.parent().unwrap().to_path_buf();
    // As if apply had been cut short before `c`; `d` has a new file at its place since.
    fs::rename(batch.join("c.png"), library.root.join("c.png")).unwrap();
    fs::write(library.root.join("d.png"), photo_bytes(9)).unwrap();

    let moved = apply::moved(&library.root, &manifest).unwrap();

    let paths: Vec<&Path> = moved.iter().map(|photo| photo.rel_path.as_path()).collect();
    assert_eq!(paths, [Path::new("a.png"), Path::new("sub/b.png"), Path::new("d.png")]);
    assert_eq!(moved[0].size, rejects[0].stamp.size);
    assert!(batch.join("a.png").is_file() && !library.root.join("a.png").exists());
    assert!(matches!(
        apply::moved(&library.root, &batch.join("nothing.json")),
        Err(UndoError::Manifest { .. })
    ));
    assert!(matches!(
        apply::moved(&library.root.join("gone"), &manifest),
        Err(UndoError::Library { .. })
    ));
}
