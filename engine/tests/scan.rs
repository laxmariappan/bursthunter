mod common;

use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, UNIX_EPOCH};

use bursthunter_engine::fixtures;
use bursthunter_engine::scan::{FileEntry, REVIEW_DIR, ScanError, scan};
use common::temp_dir;

fn touch(root: &Path, rel_path: &str) {
    let path = root.join(rel_path);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, rel_path).unwrap();
}

fn paths(entries: &[FileEntry]) -> Vec<&str> {
    entries.iter().map(|e| e.rel_path.to_str().unwrap()).collect()
}

#[test]
fn finds_supported_images_recursively_in_a_stable_order() {
    let tmp = temp_dir();
    for file in [
        "z.jpg",
        "b/deep/er/c.WebP",
        "a.JPEG",
        "b/d.Png",
        "b.jpg",
        "notes.txt",
        "raw.cr3",
        "jpg",
        "x.jpg.bak",
    ] {
        touch(tmp.path(), file);
    }
    touch(tmp.path(), "folder.jpg/inside.jpg");

    let report = scan(tmp.path()).unwrap();

    assert_eq!(
        paths(&report.files),
        [
            "a.JPEG",
            "b/d.Png",
            "b/deep/er/c.WebP",
            "b.jpg",
            "folder.jpg/inside.jpg",
            "z.jpg"
        ]
    );
    assert!(report.heic.is_empty());
    assert!(report.problems.is_empty());
}

#[test]
fn reports_size_and_full_precision_mtime() {
    let tmp = temp_dir();
    touch(tmp.path(), "sub/a.jpg");
    let modified = UNIX_EPOCH + Duration::new(1_700_000_000, 123_456_000);
    fs::File::options()
        .write(true)
        .open(tmp.path().join("sub/a.jpg"))
        .unwrap()
        .set_modified(modified)
        .unwrap();

    let report = scan(tmp.path()).unwrap();

    let entry = &report.files[0];
    assert_eq!(entry.rel_path, PathBuf::from("sub/a.jpg"));
    assert_eq!(entry.size, "sub/a.jpg".len() as u64);
    assert_eq!(entry.mtime, modified);
    assert_eq!(entry.mtime_nanos(), 1_700_000_000_123_456_000);

    let before_1970 = FileEntry {
        mtime: UNIX_EPOCH - Duration::from_nanos(5_000),
        ..entry.clone()
    };
    assert_eq!(before_1970.mtime_nanos(), -5_000);
}

#[test]
fn skips_hidden_entries_review_folders_and_photos_libraries() {
    let tmp = temp_dir();
    let review = format!("{REVIEW_DIR}/2026-01-01/a.jpg");
    for file in [
        "keep.jpg",
        ".hidden.jpg",
        "._keep.jpg",
        ".cache/a.jpg",
        review.as_str(),
        "nested/_BurstHunter_Review/a.jpg",
        "Photos Library.photoslibrary/originals/0/a.jpg",
        "nested/Old.PhotosLibrary/a.heic",
    ] {
        touch(tmp.path(), file);
    }

    let report = scan(tmp.path()).unwrap();

    assert_eq!(paths(&report.files), ["keep.jpg"]);
    assert!(report.heic.is_empty());
}

#[test]
fn heic_files_are_listed_separately() {
    let tmp = temp_dir();
    for file in ["b.HEIF", "a/c.heic", "d.jpg"] {
        touch(tmp.path(), file);
    }

    let report = scan(tmp.path()).unwrap();

    assert_eq!(paths(&report.files), ["d.jpg"]);
    assert_eq!(paths(&report.heic), ["a/c.heic", "b.HEIF"]);
}

#[cfg(unix)]
#[test]
fn symlinks_are_not_followed() {
    use std::os::unix::fs::symlink;
    let tmp = temp_dir();
    let (library, outside) = (tmp.path().join("library"), tmp.path().join("outside"));
    touch(&library, "real/a.jpg");
    touch(&outside, "secret.jpg");
    symlink(&outside, library.join("escape")).unwrap();
    symlink(outside.join("secret.jpg"), library.join("secret.jpg")).unwrap();
    symlink(&library, library.join("real/loop")).unwrap();
    symlink(library.join("real/a.jpg"), library.join("alias.jpg")).unwrap();
    symlink(library.join("gone.jpg"), library.join("dangling.jpg")).unwrap();

    let report = scan(&library).unwrap();
    assert_eq!(paths(&report.files), ["real/a.jpg"]);
    assert!(report.problems.is_empty());

    // The root itself may be a symlink: the user chose it.
    symlink(&library, tmp.path().join("shortcut")).unwrap();
    assert_eq!(scan(&tmp.path().join("shortcut")).unwrap().files, report.files);
}

#[test]
fn a_photos_library_is_not_a_folder_library() {
    let tmp = temp_dir();
    touch(tmp.path(), "Fake.photoslibrary/originals/a.jpg");
    for root in ["Fake.photoslibrary", "Fake.photoslibrary/originals"] {
        let error = scan(&tmp.path().join(root)).unwrap_err();
        assert!(matches!(error, ScanError::PhotosLibrary(_)), "{root}: {error}");
    }
}

#[test]
fn a_missing_root_or_a_file_is_a_typed_error() {
    let tmp = temp_dir();
    touch(tmp.path(), "a.jpg");
    assert!(matches!(scan(&tmp.path().join("nope")), Err(ScanError::NotFound(_))));
    assert!(matches!(
        scan(&tmp.path().join("a.jpg")),
        Err(ScanError::NotADirectory(_))
    ));
}

#[cfg(unix)]
mod permissions {
    use std::os::unix::fs::PermissionsExt;

    use super::*;

    /// Removes all access, and gives it back on drop so the temp dir can be cleaned up.
    struct Locked(PathBuf);

    impl Locked {
        fn new(path: PathBuf) -> Self {
            fs::set_permissions(&path, fs::Permissions::from_mode(0o000)).unwrap();
            Self(path)
        }
    }

    impl Drop for Locked {
        fn drop(&mut self) {
            let _ = fs::set_permissions(&self.0, fs::Permissions::from_mode(0o755));
        }
    }

    #[test]
    fn an_unreadable_root_is_permission_denied() {
        let tmp = temp_dir();
        touch(tmp.path(), "library/sub/a.jpg");
        let _locked = Locked::new(tmp.path().join("library"));

        for root in ["library", "library/sub"] {
            let error = scan(&tmp.path().join(root)).unwrap_err();
            assert!(matches!(error, ScanError::PermissionDenied(_)), "{root}: {error}");
        }
    }

    #[test]
    fn an_unreadable_subdirectory_is_reported_and_the_rest_is_scanned() {
        let tmp = temp_dir();
        touch(tmp.path(), "a.jpg");
        touch(tmp.path(), "private/b.jpg");
        touch(tmp.path(), "z/c.jpg");
        let _locked = Locked::new(tmp.path().join("private"));

        let report = scan(tmp.path()).unwrap();

        assert_eq!(paths(&report.files), ["a.jpg", "z/c.jpg"]);
        assert_eq!(report.problems.len(), 1);
        assert_eq!(report.problems[0].rel_path, PathBuf::from("private"));
        assert_eq!(report.problems[0].error.kind(), std::io::ErrorKind::PermissionDenied);
    }
}

#[test]
fn scanning_the_fixtures_finds_exactly_the_expected_photos() {
    let tmp = temp_dir();
    let out = tmp.path().join("set");
    let expected = fixtures::generate(&out).unwrap();

    let report = scan(&out).unwrap();

    let found: BTreeSet<&str> = paths(&report.files).into_iter().collect();
    assert_eq!(found, expected.files.iter().map(|f| f.rel_path.as_str()).collect());
    assert!(report.heic.is_empty() && report.problems.is_empty());
    assert_eq!(
        scan(&out).unwrap().files,
        report.files,
        "an unchanged folder scans identically"
    );
}
