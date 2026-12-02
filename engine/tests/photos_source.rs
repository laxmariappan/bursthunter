//! The Apple Photos source against fake libraries (PRD P2, P3, P4, P7).

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use bursthunter_engine::fixtures::{FAKE_LIBRARY, FakeAsset, FakeLibrary, FixtureError};
use bursthunter_engine::photos_source::{Asset, AssetTable, Counts, FileKind, Listing, PhotosError, read};
use rusqlite::Connection;
use tempfile::TempDir;

const T0: i64 = 1_773_446_400_000;

struct Setup {
    tmp: TempDir,
    library: FakeLibrary,
}

impl Setup {
    fn new(table: AssetTable) -> Self {
        let tmp = tempfile::tempdir().unwrap();
        let library = FakeLibrary::create(tmp.path(), table).unwrap();
        Self { tmp, library }
    }

    fn cache(&self) -> PathBuf {
        self.tmp.path().join("cache")
    }

    fn read(&self) -> Result<Listing, PhotosError> {
        read(self.library.root(), &self.cache())
    }

    fn add(&self, asset: &FakeAsset, files: &[(&str, usize)]) {
        self.library.add_asset(asset).unwrap();
        for (path, size) in files {
            self.library.add_file(path, &vec![7; *size]).unwrap();
        }
    }

    fn sql(&self, sql: &str) {
        let database = Connection::open(self.library.root().join("database/Photos.sqlite")).unwrap();
        database.execute_batch(sql).unwrap();
    }
}

fn asset<'a>(listing: &'a Listing, wanted: &FakeAsset) -> &'a Asset {
    listing.assets.iter().find(|a| a.uuid == wanted.uuid).unwrap()
}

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
fn lists_photos_and_counts_what_is_local_in_both_schemas() {
    for table in [AssetTable::Asset, AssetTable::GenericAsset] {
        let setup = Setup::new(table);
        let original = FakeAsset::photo(1, T0 + 2_500);
        setup.add(
            &original,
            &[
                (&original.original(), 100),
                (&original.derivative("_1_105_c.jpeg"), 500),
            ],
        );
        let optimised = FakeAsset::photo(2, T0);
        setup.add(&optimised, &[(&optimised.derivative("_1_105_c.jpeg"), 50)]);
        let cloud_only = FakeAsset::photo(3, T0 + 1_000);
        setup.add(&cloud_only, &[]);
        let hidden = FakeAsset {
            hidden: true,
            ..FakeAsset::photo(4, T0 + 3_000)
        };
        setup.add(&hidden, &[(&hidden.original(), 10)]);
        let trashed = FakeAsset {
            trashed: true,
            ..FakeAsset::photo(5, T0)
        };
        setup.add(&trashed, &[(&trashed.original(), 10)]);
        let video = FakeAsset {
            kind: 1,
            ..FakeAsset::photo(6, T0)
        };
        setup.add(&video, &[]);
        let nameless = FakeAsset {
            uuid: "../../etc".into(),
            ..FakeAsset::photo(7, T0)
        };
        setup.add(&nameless, &[]);

        let listing = setup.read().unwrap();

        assert_eq!(listing.table, table);
        let expected = Counts {
            total: 4,
            originals: 2,
            derivatives: 1,
            not_downloaded: 1,
            hidden: 1,
            skipped_non_images: 1,
            unusable_rows: 1,
            refused_paths: 0,
        };
        assert_eq!(listing.counts, expected);
        assert_eq!(listing.counts.local(), 3);
        let order: Vec<_> = listing.assets.iter().map(|a| a.uuid.as_str()).collect();
        assert_eq!(
            order,
            [&optimised, &cloud_only, &original, &hidden].map(|a| a.uuid.as_str())
        );

        let found = asset(&listing, &original);
        assert_eq!(
            (found.directory.as_str(), &found.filename),
            (original.directory.as_str(), &original.filename)
        );
        assert_eq!(
            (found.captured_at_ms, found.modified_at_ms),
            (Some(T0 + 2_500), Some(T0 + 2_500))
        );
        assert_eq!((found.width, found.height, found.hidden), (4032, 3024, false));
        let file = found.file.as_ref().unwrap();
        assert_eq!((file.kind, file.size), (FileKind::Original, 100));
        assert_eq!(file.path, listing.library.join(original.original()));
        assert_eq!(
            asset(&listing, &optimised).file.as_ref().unwrap().kind,
            FileKind::Derivative
        );
        assert!(asset(&listing, &cloud_only).file.is_none());
        assert!(asset(&listing, &hidden).hidden);
    }
}

#[test]
fn the_largest_picture_among_the_derivatives_stands_in() {
    let setup = Setup::new(AssetTable::Asset);
    let wanted = FakeAsset::photo(1, T0);
    // Same first character, so the same folder.
    let neighbour = FakeAsset::photo(17, T0);
    setup.add(
        &wanted,
        &[
            (&wanted.derivative("_1_105_c.jpeg"), 200),
            (&wanted.master_derivative("_4_5005_c.jpeg"), 300),
            (&wanted.derivative("_2_100_a.mov"), 900),
            (&wanted.derivative(".THM"), 900),
            (&wanted.derivative("0_1.jpeg"), 900),
            (&wanted.derivative("_empty.jpeg"), 0),
        ],
    );
    setup.add(&neighbour, &[(&neighbour.derivative("_1_105_c.jpeg"), 800)]);

    let listing = setup.read().unwrap();

    let file = asset(&listing, &wanted).file.clone().unwrap();
    assert_eq!(
        file.path,
        listing.library.join(wanted.master_derivative("_4_5005_c.jpeg"))
    );
    assert_eq!(asset(&listing, &neighbour).file.as_ref().unwrap().size, 800);
}

#[test]
fn a_raw_original_gives_way_to_its_derivative() {
    let setup = Setup::new(AssetTable::Asset);
    let mut raw = FakeAsset::photo(1, T0);
    raw.filename = format!("{}.dng", raw.uuid);
    setup.add(&raw, &[(&raw.original(), 900), (&raw.derivative("_1_105_c.jpeg"), 50)]);

    let listing = setup.read().unwrap();

    assert_eq!(asset(&listing, &raw).file.as_ref().unwrap().kind, FileKind::Derivative);
}

#[cfg(unix)]
#[test]
fn stored_locations_cannot_lead_out_of_the_library() {
    use std::os::unix::fs::symlink;

    let setup = Setup::new(AssetTable::Asset);
    let outside = setup.tmp.path().join("outside");
    fs::create_dir(&outside).unwrap();
    fs::write(outside.join("secret.jpg"), b"secret").unwrap();
    let root = setup.library.root().to_path_buf();
    let at = |number, directory: &str, filename: &str| FakeAsset {
        directory: directory.into(),
        filename: filename.into(),
        ..FakeAsset::photo(number, T0)
    };
    let hostile = [
        at(1, "../../outside", "secret.jpg"),
        at(2, outside.to_str().unwrap(), "secret.jpg"),
        at(3, "0", "../../../outside/secret.jpg"),
        // Inside the library, but not inside originals/.
        at(4, "..", "database.jpg"),
        at(5, "linked", "secret.jpg"),
        at(6, "0", "link.jpg"),
    ];
    for asset in &hostile {
        setup.add(asset, &[]);
    }
    fs::write(root.join("database.jpg"), b"not a photo").unwrap();
    fs::create_dir(root.join("originals/0")).unwrap();
    symlink(&outside, root.join("originals/linked")).unwrap();
    symlink(outside.join("secret.jpg"), root.join("originals/0/link.jpg")).unwrap();
    // A rendition that is a link, and a whole folder of renditions that is one.
    let linked_file = FakeAsset::photo(8, T0);
    setup.add(&linked_file, &[]);
    let link = root.join(linked_file.derivative("_1_105_c.jpeg"));
    fs::create_dir(link.parent().unwrap()).unwrap();
    symlink(outside.join("secret.jpg"), link).unwrap();
    let linked_folder = FakeAsset::photo(9, T0);
    setup.add(&linked_folder, &[]);
    fs::write(outside.join(format!("{}_1.jpeg", linked_folder.uuid)), b"secret").unwrap();
    symlink(&outside, root.join("resources/derivatives/9")).unwrap();

    let listing = setup.read().unwrap();

    assert!(listing.assets.iter().all(|asset| asset.file.is_none()));
    assert_eq!(listing.counts.not_downloaded, 8);
    assert_eq!(listing.counts.refused_paths, 6);
}

#[cfg(unix)]
#[test]
fn originals_that_are_a_link_out_of_the_library_are_an_error() {
    let setup = Setup::new(AssetTable::Asset);
    let originals = setup.library.root().join("originals");
    fs::remove_dir(&originals).unwrap();
    std::os::unix::fs::symlink(setup.tmp.path(), originals).unwrap();

    assert!(matches!(setup.read(), Err(PhotosError::OutsideLibrary(_))));
}

#[test]
fn reads_a_library_in_use_without_changing_it_and_removes_the_copy() {
    let setup = Setup::new(AssetTable::Asset);
    let photo = FakeAsset::photo(1, T0);
    setup.add(&photo, &[(&photo.original(), 10)]);
    let wal = setup.library.root().join("database/Photos.sqlite-wal");
    assert!(
        fs::metadata(&wal).unwrap().len() > 0,
        "the row should only be in the -wal"
    );
    let before = picture(setup.library.root());

    let listing = setup.read().unwrap();

    assert_eq!(listing.counts.total, 1);
    assert_eq!(picture(setup.library.root()), before);
    assert_eq!(fs::read_dir(setup.cache()).unwrap().count(), 0);
}

#[test]
fn reads_a_closed_library() {
    let Setup { tmp, library } = Setup::new(AssetTable::Asset);
    library.add_asset(&FakeAsset::photo(1, T0)).unwrap();
    let root = library.root().to_path_buf();
    drop(library);
    assert!(!root.join("database/Photos.sqlite-wal").exists());
    let before = picture(&root);

    let listing = read(&root, &tmp.path().join("cache")).unwrap();

    assert_eq!(listing.counts.not_downloaded, 1);
    assert_eq!(picture(&root), before);
}

#[test]
fn a_changed_asset_has_a_new_modification_date() {
    let setup = Setup::new(AssetTable::Asset);
    let photo = FakeAsset::photo(1, T0);
    setup.add(&photo, &[]);
    setup.sql("UPDATE ZASSET SET ZMODIFICATIONDATE = ZMODIFICATIONDATE + 60");
    assert_eq!(setup.read().unwrap().assets[0].modified_at_ms, Some(T0 + 60_000));

    setup.sql("UPDATE ZASSET SET ZMODIFICATIONDATE = NULL, ZDATECREATED = 0");
    let listing = setup.read().unwrap();
    assert_eq!(listing.assets[0].modified_at_ms, None);
    assert_eq!(listing.assets[0].captured_at_ms, Some(978_307_200_000));
}

#[test]
fn an_unknown_schema_is_a_typed_error() {
    let setup = Setup::new(AssetTable::Asset);
    setup.sql("ALTER TABLE ZASSET DROP COLUMN ZHIDDEN; ALTER TABLE ZASSET DROP COLUMN ZKIND");
    match setup.read() {
        Err(PhotosError::MissingColumns { table, columns }) => {
            assert_eq!((table, columns), ("ZASSET", vec!["ZHIDDEN", "ZKIND"]));
        }
        other => panic!("{other:?}"),
    }

    setup.sql("ALTER TABLE ZASSET RENAME TO ZSOMETHING");
    assert!(matches!(setup.read(), Err(PhotosError::NoAssetTable)));
    assert_eq!(fs::read_dir(setup.cache()).unwrap().count(), 0);
}

#[test]
fn what_is_not_a_readable_library_is_a_typed_error() {
    let tmp = tempfile::tempdir().unwrap();
    let cache = tmp.path().join("cache");
    let at = |path: &str| read(&tmp.path().join(path), &cache);
    assert!(matches!(at("Missing.photoslibrary"), Err(PhotosError::NotFound(_))));
    fs::create_dir(tmp.path().join("folder")).unwrap();
    assert!(matches!(at("folder"), Err(PhotosError::NotALibrary(_))));
    fs::create_dir_all(tmp.path().join("Empty.photoslibrary/database")).unwrap();
    assert!(matches!(at("Empty.photoslibrary"), Err(PhotosError::NoDatabase(_))));
    fs::write(tmp.path().join("Empty.photoslibrary/database/Photos.sqlite"), [1; 4096]).unwrap();
    assert!(matches!(at("Empty.photoslibrary"), Err(PhotosError::Database(_))));
}

#[test]
fn the_database_is_never_copied_into_a_photos_library() {
    let setup = Setup::new(AssetTable::Asset);
    let before = picture(setup.library.root());
    for cache in [
        setup.library.root().join("cache"),
        setup.tmp.path().join("Other.photoslibrary/cache"),
    ] {
        let result = read(setup.library.root(), &cache);
        assert!(matches!(result, Err(PhotosError::ForbiddenCache(_))));
        assert!(!cache.exists());
    }
    assert_eq!(picture(setup.library.root()), before);
}

#[cfg(unix)]
#[test]
fn a_database_we_may_not_read_is_a_permission_error() {
    use std::os::unix::fs::PermissionsExt;

    let setup = Setup::new(AssetTable::Asset);
    let database = setup.library.root().join("database/Photos.sqlite");
    fs::set_permissions(&database, fs::Permissions::from_mode(0o000)).unwrap();
    // Root reads it anyway.
    if fs::File::open(&database).is_err() {
        assert!(matches!(setup.read(), Err(PhotosError::PermissionDenied { .. })));
    }
    fs::set_permissions(&database, fs::Permissions::from_mode(0o600)).unwrap();
}

#[test]
fn the_fake_library_writer_only_creates_new_libraries_in_safe_places() {
    let setup = Setup::new(AssetTable::Asset);
    let again = FakeLibrary::create(setup.tmp.path(), AssetTable::Asset);
    assert!(matches!(again, Err(FixtureError::WouldOverwrite(_))));

    let here = Path::new(env!("CARGO_MANIFEST_DIR")).join("not-a-fixture-dir");
    let pictures = Path::new(&std::env::var_os("HOME").unwrap()).join("Pictures");
    for parent in [here.as_path(), &pictures, setup.library.root()] {
        let result = FakeLibrary::create(parent, AssetTable::Asset);
        assert!(
            matches!(result, Err(FixtureError::ForbiddenDestination { .. })),
            "{parent:?}"
        );
    }
    assert!(!here.exists());
    assert!(!setup.library.root().join(FAKE_LIBRARY).exists());

    for path in ["../escape.jpg", "/absolute.jpg", "originals/../../x.jpg", ""] {
        assert!(setup.library.add_file(path, b"x").is_err(), "{path}");
    }
}
