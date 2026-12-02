//! Tests that need to make system calls fail, or to stop a batch half way.

use std::os::unix::fs::PermissionsExt;
use std::panic::{self, AssertUnwindSafe};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, UNIX_EPOCH};

use tempfile::TempDir;

use super::*;

const NAMES: [&str; 3] = ["a.jpg", "sub/b.jpg", "sub/deep/c.jpg"];

fn temp_dir() -> TempDir {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../.bursthunter-data/fixtures");
    fs::create_dir_all(&root).unwrap();
    tempfile::Builder::new().prefix("test-apply-").tempdir_in(root).unwrap()
}

fn content(name: &str) -> Vec<u8> {
    // Several buffers long.
    name.bytes().cycle().take(200_000).collect()
}

/// A library of three files, and the rejects that move them all.
fn library() -> (TempDir, Vec<Reject>) {
    let tmp = temp_dir();
    let rejects = NAMES
        .iter()
        .map(|name| {
            let path = tmp.path().join(name);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(&path, content(name)).unwrap();
            let file = fs::File::options().write(true).open(&path).unwrap();
            file.set_modified(UNIX_EPOCH + Duration::new(1_400_000_000, 5_000))
                .unwrap();
            file.set_permissions(fs::Permissions::from_mode(0o640)).unwrap();
            Reject {
                rel_path: name.into(),
                stamp: fsops::stamp(&file.metadata().unwrap()),
                content_hash: ContentHash::of(&content(name)),
            }
        })
        .collect();
    (tmp, rejects)
}

fn assert_intact(path: &Path, name: &str, reject: &Reject) {
    assert_eq!(fs::read(path).unwrap(), content(name), "{path:?}");
    let metadata = fs::metadata(path).unwrap();
    assert_eq!(fsops::stamp(&metadata), reject.stamp, "{path:?}");
    assert_eq!(metadata.permissions().mode() & 0o777, 0o640, "{path:?}");
}

const NO_EXCLUSIVE_RENAME: Primitives = Primitives {
    rename: |_, _| Err(Errno::NOTSUP),
    link: Primitives::SYSTEM.link,
};
const OTHER_DEVICE: Primitives = Primitives {
    rename: |_, _| Err(Errno::XDEV),
    link: |_, _| panic!("a link cannot cross devices"),
};
const NEITHER: Primitives = Primitives {
    rename: |_, _| Err(Errno::INVAL),
    link: |_, _| Err(Errno::OPNOTSUPP),
};
const FALLBACKS: [Primitives; 4] = [Primitives::SYSTEM, NO_EXCLUSIVE_RENAME, OTHER_DEVICE, NEITHER];

#[test]
fn every_way_of_moving_makes_a_lossless_round_trip() {
    for primitives in FALLBACKS {
        let (tmp, rejects) = library();

        let applied = apply_with(tmp.path(), &rejects, &primitives).unwrap();

        assert!(applied.failed.is_empty(), "{:?}", applied.failed);
        let manifest = applied.manifest_path.unwrap();
        for (name, reject) in NAMES.iter().zip(&rejects) {
            assert!(!tmp.path().join(name).exists());
            assert_intact(&manifest.parent().unwrap().join(name), name, reject);
        }
        let undone = undo_with(tmp.path(), &manifest, &primitives).unwrap();
        assert_eq!(undone.restored.len(), 3, "{:?}", undone.failed);
        for (name, reject) in NAMES.iter().zip(&rejects) {
            assert!(!manifest.parent().unwrap().join(name).exists());
            assert_intact(&tmp.path().join(name), name, reject);
        }
    }
}

#[test]
fn no_way_of_moving_replaces_a_file() {
    for primitives in FALLBACKS {
        let (tmp, rejects) = library();
        fs::write(tmp.path().join("taken.jpg"), b"precious").unwrap();
        let root = Dir::open(tmp.path()).unwrap();
        let from = Spot::new(root.clone(), "a.jpg".as_ref());
        let to = Spot::new(root, "taken.jpg".as_ref());

        let outcome = fsops::move_no_replace(&from, &to, rejects[0].stamp, &primitives);

        // Across devices a link is never tried, so `OTHER_DEVICE` goes straight to the copy.
        assert!(matches!(outcome, Err(FileError::Exists)), "{outcome:?}");
        assert_eq!(fs::read(tmp.path().join("taken.jpg")).unwrap(), b"precious");
        assert_intact(&tmp.path().join("a.jpg"), "a.jpg", &rejects[0]);
    }
}

#[test]
fn a_move_that_cannot_remove_the_original_leaves_no_second_copy() {
    for primitives in [NO_EXCLUSIVE_RENAME, OTHER_DEVICE, NEITHER] {
        let (tmp, rejects) = library();
        let folder = tmp.path().join("sub");
        fs::set_permissions(&folder, fs::Permissions::from_mode(0o555)).unwrap();

        let applied = apply_with(tmp.path(), &rejects[1..2], &primitives);
        fs::set_permissions(&folder, fs::Permissions::from_mode(0o755)).unwrap();
        let applied = applied.unwrap();

        assert!(matches!(applied.failed[0].error, FileError::Io(_)), "{applied:?}");
        assert!(!applied.manifest_path.unwrap().parent().unwrap().join(NAMES[1]).exists());
        assert_intact(&tmp.path().join(NAMES[1]), NAMES[1], &rejects[1]);
    }
}

#[test]
fn a_batch_cut_short_can_be_undone() {
    static CALLS: AtomicUsize = AtomicUsize::new(0);
    let crashing = Primitives {
        rename: |from, to| {
            assert!(CALLS.fetch_add(1, Ordering::SeqCst) < 2, "power cut");
            (Primitives::SYSTEM.rename)(from, to)
        },
        ..Primitives::SYSTEM
    };
    let (tmp, rejects) = library();

    let crash = panic::catch_unwind(AssertUnwindSafe(|| apply_with(tmp.path(), &rejects, &crashing)));

    assert!(crash.is_err());
    assert!(!tmp.path().join(NAMES[0]).exists() && tmp.path().join(NAMES[2]).exists());
    // The manifest was complete before anything moved.
    let batch = fs::read_dir(tmp.path().join(REVIEW_DIR))
        .unwrap()
        .next()
        .unwrap()
        .unwrap();
    let undone = undo(tmp.path(), &batch.path().join(MANIFEST_FILE)).unwrap();
    assert_eq!(undone.restored, [PathBuf::from(NAMES[0]), PathBuf::from(NAMES[1])]);
    assert_eq!(undone.in_place, [PathBuf::from(NAMES[2])]);
    for (name, reject) in NAMES.iter().zip(&rejects) {
        assert_intact(&tmp.path().join(name), name, reject);
    }
}

#[test]
fn copies_left_by_an_interrupted_move_are_not_in_the_way_and_not_removed() {
    let (tmp, rejects) = library();
    let manifest = apply(tmp.path(), &rejects).unwrap().manifest_path.unwrap();
    let batch = manifest.parent().unwrap();
    // As after a crash between copying and removing: the original is back or never left, and the review folder
    // holds a whole copy of one photo and half a copy of another.
    fs::write(tmp.path().join(NAMES[0]), content(NAMES[0])).unwrap();
    fs::write(tmp.path().join(NAMES[1]), content(NAMES[1])).unwrap();
    fs::write(batch.join(NAMES[1]), &content(NAMES[1])[..1000]).unwrap();

    let undone = undo(tmp.path(), &manifest).unwrap();

    assert_eq!(undone.in_place, [PathBuf::from(NAMES[0]), PathBuf::from(NAMES[1])]);
    assert_eq!(undone.restored, [PathBuf::from(NAMES[2])]);
    assert_eq!(fs::read(batch.join(NAMES[0])).unwrap(), content(NAMES[0]));
    assert_eq!(fs::read(batch.join(NAMES[1])).unwrap().len(), 1000);
}

#[test]
fn a_destination_that_appears_during_undo_is_reported_and_kept() {
    let (tmp, rejects) = library();
    let manifest = apply(tmp.path(), &rejects).unwrap().manifest_path.unwrap();
    // Created after the checks, just before the move.
    let racing = Primitives {
        rename: |from, to| {
            if from.name == "a.jpg" {
                std::io::Write::write_all(&mut to.dir.create_file(&to.name)?, b"newcomer").map_err(|_| Errno::IO)?;
            }
            (Primitives::SYSTEM.rename)(from, to)
        },
        ..Primitives::SYSTEM
    };

    let undone = undo_with(tmp.path(), &manifest, &racing).unwrap();

    assert!(matches!(undone.failed[0].error, FileError::Exists), "{undone:?}");
    assert_eq!(undone.restored.len(), 2);
    assert_eq!(fs::read(tmp.path().join("a.jpg")).unwrap(), b"newcomer");
    assert_eq!(
        fs::read(manifest.parent().unwrap().join("a.jpg")).unwrap(),
        content("a.jpg")
    );
}

#[test]
fn a_taken_batch_name_gets_a_number() {
    let tmp = temp_dir();
    fs::write(tmp.path().join("stem-2"), b"a file in the way").unwrap();
    let review = Dir::open(tmp.path()).unwrap();

    let names: Vec<String> = (0..3).map(|_| claim_batch(&review, "stem").unwrap().0).collect();

    assert_eq!(names, ["stem", "stem-3", "stem-4"]);
}
