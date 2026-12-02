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
    ..Primitives::SYSTEM
};
/// As on exFAT.
const NEITHER: Primitives = Primitives {
    rename: |_, _| Err(Errno::INVAL),
    link: |_, _| Err(Errno::OPNOTSUPP),
    ..Primitives::SYSTEM
};
const OTHER_DEVICE: Primitives = Primitives {
    rename: |from, to| {
        // A finished copy is in the folder of its final name already.
        if is_partial(from) {
            (Primitives::SYSTEM.rename)(from, to)
        } else {
            Err(Errno::XDEV)
        }
    },
    link: |_, _| panic!("a link cannot cross devices"),
    ..Primitives::SYSTEM
};
const OTHER_DEVICE_TO_EXFAT: Primitives = Primitives {
    rename: |from, _| Err(if is_partial(from) { Errno::NOTSUP } else { Errno::XDEV }),
    link: |_, _| Err(Errno::OPNOTSUPP),
    ..Primitives::SYSTEM
};
const FALLBACKS: [Primitives; 5] = [
    Primitives::SYSTEM,
    NO_EXCLUSIVE_RENAME,
    NEITHER,
    OTHER_DEVICE,
    OTHER_DEVICE_TO_EXFAT,
];

fn is_partial(spot: &Spot) -> bool {
    spot.name.to_string_lossy().starts_with(fsops::PARTIAL)
}

/// Names of this module's helper files anywhere below `dir`.
fn helpers(dir: &Path) -> Vec<PathBuf> {
    let mut found = Vec::new();
    for entry in fs::read_dir(dir).unwrap() {
        let entry = entry.unwrap();
        if entry.file_type().unwrap().is_dir() {
            found.extend(helpers(&entry.path()));
        } else if entry.file_name().to_string_lossy().starts_with(".bursthunter-") {
            found.push(entry.path());
        }
    }
    found
}

/// Writes half of the photo, then dies.
fn half_a_copy(from: &mut fs::File, to: &mut fs::File) -> io::Result<ContentHash> {
    let mut half = vec![0; 100_000];
    io::Read::read_exact(from, &mut half)?;
    io::Write::write_all(to, &half)?;
    panic!("killed while copying");
}

fn only_batch(library: &Path) -> PathBuf {
    let mut batches = fs::read_dir(library.join(REVIEW_DIR)).unwrap();
    batches.next().unwrap().unwrap().path()
}

#[test]
fn every_way_of_moving_makes_a_lossless_round_trip() {
    for primitives in FALLBACKS {
        let (tmp, rejects) = library();

        let applied = apply_with(tmp.path(), &rejects, &primitives, |_| Ok(())).unwrap();

        assert!(applied.failed.is_empty(), "{:?}", applied.failed);
        let manifest = applied.manifest_path.unwrap();
        for (name, reject) in NAMES.iter().zip(&rejects) {
            assert!(!tmp.path().join(name).exists());
            assert_intact(&manifest.parent().unwrap().join(name), name, reject);
        }
        assert!(helpers(tmp.path()).is_empty(), "{:?}", helpers(tmp.path()));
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

        let outcome = fsops::move_no_replace(&from, &to, rejects[0].stamp, rejects[0].content_hash, &primitives);

        // Across devices a link is never tried, so `OTHER_DEVICE` goes straight to the copy.
        assert!(matches!(outcome, Err(FileError::Exists)), "{outcome:?}");
        assert_eq!(fs::read(tmp.path().join("taken.jpg")).unwrap(), b"precious");
        assert_intact(&tmp.path().join("a.jpg"), "a.jpg", &rejects[0]);
        assert!(helpers(tmp.path()).is_empty(), "{:?}", helpers(tmp.path()));
    }
}

#[test]
fn a_move_that_cannot_remove_the_original_leaves_no_second_copy() {
    for primitives in &FALLBACKS[1..] {
        let (tmp, rejects) = library();
        let folder = tmp.path().join("sub");
        fs::set_permissions(&folder, fs::Permissions::from_mode(0o555)).unwrap();

        let applied = apply_with(tmp.path(), &rejects[1..2], primitives, |_| Ok(()));
        fs::set_permissions(&folder, fs::Permissions::from_mode(0o755)).unwrap();
        let applied = applied.unwrap();

        assert!(matches!(applied.failed[0].error, FileError::Io(_)), "{applied:?}");
        assert!(!applied.manifest_path.unwrap().parent().unwrap().join(NAMES[1]).exists());
        assert_intact(&tmp.path().join(NAMES[1]), NAMES[1], &rejects[1]);
        assert!(helpers(tmp.path()).is_empty(), "{:?}", helpers(tmp.path()));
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

    let crash = panic::catch_unwind(AssertUnwindSafe(|| {
        apply_with(tmp.path(), &rejects, &crashing, |_| Ok(()))
    }));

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

#[test]
fn an_undo_killed_while_copying_never_shows_a_partial_photo_and_can_be_run_again() {
    for primitives in [OTHER_DEVICE, OTHER_DEVICE_TO_EXFAT] {
        let (tmp, rejects) = library();
        let manifest = apply(tmp.path(), &rejects).unwrap().manifest_path.unwrap();
        let dying = Primitives {
            copy: half_a_copy,
            ..primitives
        };

        let crash = panic::catch_unwind(AssertUnwindSafe(|| undo_with(tmp.path(), &manifest, &dying)));

        assert!(crash.is_err());
        assert!(!tmp.path().join(NAMES[0]).exists());
        assert_eq!(helpers(tmp.path()).len(), 1);
        let undone = undo_with(tmp.path(), &manifest, &primitives).unwrap();
        assert_eq!(undone.restored.len(), 3, "{undone:?}");
        for (name, reject) in NAMES.iter().zip(&rejects) {
            assert_intact(&tmp.path().join(name), name, reject);
        }
        assert!(helpers(tmp.path()).is_empty(), "{:?}", helpers(tmp.path()));
    }
}

#[test]
fn an_apply_killed_while_copying_never_shows_a_partial_photo_and_can_be_undone() {
    let (tmp, rejects) = library();
    let dying = Primitives {
        copy: half_a_copy,
        ..OTHER_DEVICE
    };

    let crash = panic::catch_unwind(AssertUnwindSafe(|| {
        apply_with(tmp.path(), &rejects, &dying, |_| Ok(()))
    }));

    assert!(crash.is_err());
    let batch = only_batch(tmp.path());
    assert!(!batch.join(NAMES[0]).exists());
    let undone = undo(tmp.path(), &batch.join(MANIFEST_FILE)).unwrap();
    assert_eq!(undone.in_place.len(), 3, "{undone:?}");
    for (name, reject) in NAMES.iter().zip(&rejects) {
        assert_intact(&tmp.path().join(name), name, reject);
    }
}

#[test]
fn an_undo_killed_between_claiming_a_name_and_filling_it_can_be_run_again() {
    for primitives in [NEITHER, OTHER_DEVICE_TO_EXFAT] {
        let (tmp, rejects) = library();
        let manifest = apply(tmp.path(), &rejects).unwrap().manifest_path.unwrap();
        let dying = Primitives {
            replace: |_, _| panic!("killed before the rename"),
            ..primitives
        };

        let crash = panic::catch_unwind(AssertUnwindSafe(|| undo_with(tmp.path(), &manifest, &dying)));

        assert!(crash.is_err());
        // All that can be left at a final name: nothing but an empty claim, noted as such.
        assert_eq!(fs::read(tmp.path().join(NAMES[0])).unwrap(), b"");
        assert_intact(&manifest.parent().unwrap().join(NAMES[0]), NAMES[0], &rejects[0]);
        let undone = undo_with(tmp.path(), &manifest, &primitives).unwrap();
        assert_eq!(undone.restored.len(), 3, "{undone:?}");
        for (name, reject) in NAMES.iter().zip(&rejects) {
            assert_intact(&tmp.path().join(name), name, reject);
        }
        assert!(helpers(tmp.path()).is_empty(), "{:?}", helpers(tmp.path()));
    }
}

#[test]
fn an_apply_killed_between_claiming_a_name_and_filling_it_can_be_undone() {
    let (tmp, rejects) = library();
    let dying = Primitives {
        replace: |_, _| panic!("killed before the rename"),
        ..NEITHER
    };

    let crash = panic::catch_unwind(AssertUnwindSafe(|| {
        apply_with(tmp.path(), &rejects, &dying, |_| Ok(()))
    }));

    assert!(crash.is_err());
    let undone = undo(tmp.path(), &only_batch(tmp.path()).join(MANIFEST_FILE)).unwrap();
    assert_eq!(undone.in_place.len(), 3, "{undone:?}");
    for (name, reject) in NAMES.iter().zip(&rejects) {
        assert_intact(&tmp.path().join(name), name, reject);
    }
}

/// Moves over the reservation, then dies before the note that went with it is removed.
const DIES_BEFORE_REMOVING_THE_NOTE: Primitives = Primitives {
    replace: |from, to| {
        (Primitives::SYSTEM.replace)(from, to)?;
        panic!("killed after the rename")
    },
    ..NEITHER
};

/// The two ways of moving that leave notes, each dying before it removes its first one.
const DYING_WITH_A_NOTE: [(Primitives, Primitives); 2] = [
    (NEITHER, DIES_BEFORE_REMOVING_THE_NOTE),
    (
        OTHER_DEVICE_TO_EXFAT,
        Primitives {
            replace: DIES_BEFORE_REMOVING_THE_NOTE.replace,
            ..OTHER_DEVICE_TO_EXFAT
        },
    ),
];

/// Where the note claiming `name` in `folder` goes.
fn note(folder: &Path, name: &str) -> PathBuf {
    let hash = ContentHash::of(name.as_bytes()).to_string();
    folder.join(format!(".bursthunter-claim-{}", &hash[..16]))
}

#[test]
fn an_undo_killed_before_removing_its_note_leaves_none_when_run_again() {
    for (primitives, dying) in DYING_WITH_A_NOTE {
        let (tmp, rejects) = library();
        let manifest = apply(tmp.path(), &rejects).unwrap().manifest_path.unwrap();

        let crash = panic::catch_unwind(AssertUnwindSafe(|| undo_with(tmp.path(), &manifest, &dying)));

        assert!(crash.is_err());
        assert_intact(&tmp.path().join(NAMES[0]), NAMES[0], &rejects[0]);
        assert_eq!(helpers(tmp.path()), [note(tmp.path(), "a.jpg")]);
        let undone = undo_with(tmp.path(), &manifest, &primitives).unwrap();
        assert!(undone.failed.is_empty() && undone.missing.is_empty(), "{undone:?}");
        for (name, reject) in NAMES.iter().zip(&rejects) {
            assert_intact(&tmp.path().join(name), name, reject);
        }
        assert!(helpers(tmp.path()).is_empty(), "{:?}", helpers(tmp.path()));
    }
}

#[test]
fn an_apply_killed_before_removing_its_note_leaves_none_after_undo() {
    for (primitives, dying) in DYING_WITH_A_NOTE {
        let (tmp, rejects) = library();

        let crash = panic::catch_unwind(AssertUnwindSafe(|| {
            apply_with(tmp.path(), &rejects, &dying, |_| Ok(()))
        }));

        assert!(crash.is_err());
        let batch = only_batch(tmp.path());
        assert_eq!(helpers(tmp.path()).len(), 1);
        assert!(note(&batch, "a.jpg").is_file());
        let undone = undo_with(tmp.path(), &batch.join(MANIFEST_FILE), &primitives).unwrap();
        assert!(undone.failed.is_empty() && undone.missing.is_empty(), "{undone:?}");
        for (name, reject) in NAMES.iter().zip(&rejects) {
            assert_intact(&tmp.path().join(name), name, reject);
        }
        assert!(helpers(tmp.path()).is_empty(), "{:?}", helpers(tmp.path()));
    }
}

#[test]
fn a_note_written_before_its_reservation_is_removed_by_undo() {
    let (tmp, rejects) = library();
    let manifest = apply(tmp.path(), &rejects[1..]).unwrap().manifest_path.unwrap();
    undo(tmp.path(), &manifest).unwrap();
    // As if apply, and an undo, had each been killed right after writing a note.
    let batch = manifest.parent().unwrap();
    fs::write(note(&batch.join("sub"), "b.jpg"), b"").unwrap();
    fs::write(note(&tmp.path().join("sub/deep"), "c.jpg"), b"").unwrap();

    let undone = undo(tmp.path(), &manifest).unwrap();

    assert_eq!(undone.in_place.len(), 2, "{undone:?}");
    assert!(helpers(tmp.path()).is_empty(), "{:?}", helpers(tmp.path()));
}

#[test]
fn a_note_that_is_not_provably_stale_and_ours_is_left_alone() {
    let (tmp, rejects) = library();
    let manifest = apply(tmp.path(), &rejects).unwrap().manifest_path.unwrap();
    undo(tmp.path(), &manifest).unwrap();
    let (root, batch) = (tmp.path(), manifest.parent().unwrap());
    // Not empty: not a note of ours.
    let written = note(root, "a.jpg");
    fs::write(&written, b"somebody's").unwrap();
    // A symlink, even to an empty file.
    fs::write(root.join("empty"), b"").unwrap();
    let link = note(&root.join("sub"), "b.jpg");
    std::os::unix::fs::symlink(root.join("empty"), &link).unwrap();
    // Another file where the photo was: it may not be back.
    fs::write(root.join(NAMES[2]), b"another picture").unwrap();
    let beside_another = note(&root.join("sub/deep"), "c.jpg");
    fs::write(&beside_another, b"").unwrap();
    let for_another_in_batch = note(&batch.join("sub/deep"), "c.jpg");
    fs::write(&for_another_in_batch, b"").unwrap();
    // A name the batch does not have.
    let unlisted = note(root, "z.jpg");
    fs::write(&unlisted, b"").unwrap();
    // A note that still vouches for an empty file in the batch.
    fs::write(batch.join(NAMES[0]), b"").unwrap();
    let vouching = note(batch, "a.jpg");
    fs::write(&vouching, b"").unwrap();
    // Something else than the photo at the name in the batch.
    fs::write(batch.join(NAMES[1]), b"half").unwrap();
    let beside_half = note(&batch.join("sub"), "b.jpg");
    fs::write(&beside_half, b"").unwrap();

    let undone = undo(root, &manifest).unwrap();

    assert_eq!(undone.in_place.len(), 3, "{undone:?}");
    assert_eq!(fs::read(&written).unwrap(), b"somebody's");
    assert!(fs::symlink_metadata(&link).unwrap().is_symlink() && root.join("empty").is_file());
    for kept in [
        &beside_another,
        &for_another_in_batch,
        &unlisted,
        &vouching,
        &beside_half,
    ] {
        assert!(kept.is_file(), "{kept:?}");
    }
    assert_eq!(fs::read(batch.join(NAMES[0])).unwrap(), b"");
    assert_eq!(fs::read(batch.join(NAMES[1])).unwrap(), b"half");
    assert_eq!(fs::read(root.join(NAMES[2])).unwrap(), b"another picture");
}

#[test]
fn an_undo_that_refuses_removes_no_note() {
    let (tmp, rejects) = library();
    let manifest = apply(tmp.path(), &rejects).unwrap().manifest_path.unwrap();
    fs::write(tmp.path().join(NAMES[0]), content(NAMES[0])).unwrap();
    let stale = note(tmp.path(), "a.jpg");
    fs::write(&stale, b"").unwrap();
    fs::write(tmp.path().join(NAMES[1]), b"in the way").unwrap();

    let outcome = undo(tmp.path(), &manifest);

    assert!(matches!(outcome, Err(UndoError::Conflicts(_))), "{outcome:?}");
    assert!(stale.is_file());
}

#[test]
fn an_empty_file_that_nothing_vouches_for_is_left_alone() {
    let (tmp, rejects) = library();
    let manifest = apply(tmp.path(), &rejects).unwrap().manifest_path.unwrap();
    fs::write(tmp.path().join(NAMES[0]), b"").unwrap();

    let outcome = undo(tmp.path(), &manifest);

    assert!(matches!(outcome, Err(UndoError::Conflicts(_))), "{outcome:?}");
    assert!(tmp.path().join(NAMES[0]).exists());
}

#[cfg(target_os = "macos")]
#[test]
fn a_copy_keeps_the_creation_date() {
    use std::os::macos::fs::FileTimesExt;
    let (tmp, rejects) = library();
    let born = UNIX_EPOCH + Duration::from_secs(1_000_000_000);
    let path = tmp.path().join(NAMES[0]);
    let file = fs::File::options().write(true).open(&path).unwrap();
    file.set_times(fs::FileTimes::new().set_created(born)).unwrap();

    let manifest = apply_with(tmp.path(), &rejects, &OTHER_DEVICE, |_| Ok(()))
        .unwrap()
        .manifest_path
        .unwrap();
    let moved = manifest.parent().unwrap().join(NAMES[0]);
    assert_eq!(fs::metadata(&moved).unwrap().created().unwrap(), born);
    undo_with(tmp.path(), &manifest, &OTHER_DEVICE).unwrap();
    assert_eq!(fs::metadata(&path).unwrap().created().unwrap(), born);
}
