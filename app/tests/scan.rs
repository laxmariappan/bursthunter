use std::cell::Cell;
use std::collections::{BTreeMap, BTreeSet};
use std::ffi::OsString;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

use app::actions::scanning::{self, LibraryLock, start_regroup, start_scan};
use app::config::data::DataDir;
use app::jobs::ScanLibrary;
use app::models::{Batch, Decision, Group, GroupKind, Library, LibraryError, LibraryKind, LibraryStatus, Photo};
use app::worker;
use bursthunter_engine::fixtures::{self, Expected, FakeLibrary};
use bursthunter_engine::photos_source::AssetTable;
use laravel::config::Env;
use laravel::model::{create, update};
use laravel::queue;
use laravel::testing::prelude::*;
use laravel::time::ToSpan;
use tempfile::TempDir;

#[laravel::test]
async fn scanning_a_folder_stores_its_photos_and_groups(_app: Application) -> laravel::Result<()> {
    let (_tmp, mut library, expected) = fixture_folder().await?;
    let files = contents(Path::new(&library.path))?;

    assert!(start_scan(&mut library).await?);

    assert_eq!(library.status, LibraryStatus::Ready);
    assert_eq!(library.error, None);
    let count = expected.files.len() as u64;
    assert_eq!((library.progress_done, library.progress_total), (count, count));
    let photos = photos(&library).await?;
    assert_eq!(photos.len(), expected.files.len());
    assert_eq!(groups(&library).await?, expected_groups(&expected));
    for photo in &photos {
        let grouped = expected
            .groups
            .iter()
            .any(|group| group.members.contains(&photo.rel_path));
        let best = expected.groups.iter().any(|group| group.best == photo.rel_path);
        let decision = match (grouped, best) {
            (false, _) => Decision::None,
            (true, true) => Decision::Keep,
            (true, false) => Decision::Reject,
        };
        assert_eq!(photo.decision, decision, "{}", photo.rel_path);
        assert_eq!(photo.score.is_some(), grouped);
        let thumbnail = laravel::config()
            .section::<DataDir>()
            .thumbs(library.id)
            .join(format!("{}.jpg", photo.content_hash));
        assert!(thumbnail.is_file());
    }
    assert_eq!(contents(Path::new(&library.path))?, files, "the library was written to");

    Ok(())
}

#[laravel::test]
async fn scanning_again_changes_nothing_and_keeps_decisions(_app: Application) -> laravel::Result<()> {
    let (_tmp, mut library, _) = fixture_folder().await?;
    start_scan(&mut library).await?;
    let group = Group::query().order_by(Group::id).first_or_fail().await?;
    let mut members = group.photos().order_by(Photo::id).get().await?;
    for photo in &mut members {
        update!(photo {
            decision: Decision::Keep
        })
        .await?;
    }
    let before = (rows(&library).await?, group_ids(&library).await?);

    assert!(start_scan(&mut library).await?);

    assert_eq!((rows(&library).await?, group_ids(&library).await?), before);
    assert_eq!(library.progress_total, 0, "nothing needed analysing again");

    Ok(())
}

#[laravel::test]
async fn a_group_that_loses_a_photo_is_picked_again_and_others_are_left(_app: Application) -> laravel::Result<()> {
    let (_tmp, mut library, expected) = fixture_folder().await?;
    start_scan(&mut library).await?;
    let burst = &expected.groups[0];
    let reject = burst.members.iter().find(|path| **path != burst.best).unwrap();
    for mut photo in photos(&library).await? {
        if photo.group_id.is_some() {
            update!(photo {
                decision: Decision::Keep
            })
            .await?;
        }
    }
    fs::remove_file(Path::new(&library.path).join(reject))?;

    start_scan(&mut library).await?;

    let photos = photos(&library).await?;
    assert_eq!(photos.len(), expected.files.len() - 1);
    for photo in photos.iter().filter(|photo| photo.group_id.is_some()) {
        let changed = burst.members.contains(&photo.rel_path) && photo.rel_path != burst.best;
        let decision = if changed { Decision::Reject } else { Decision::Keep };
        assert_eq!(photo.decision, decision, "{}", photo.rel_path);
    }

    Ok(())
}

#[laravel::test]
async fn moved_photos_are_neither_removed_nor_regrouped(_app: Application) -> laravel::Result<()> {
    let (_tmp, mut library, expected) = fixture_folder().await?;
    start_scan(&mut library).await?;
    let burst = &expected.groups[0];
    let root = PathBuf::from(&library.path);
    let batch = create!(Batch { library: &library }).await?;
    let aside = tempfile::tempdir()?;
    let mut moved = Vec::new();
    for mut photo in photos(&library).await? {
        if burst.members.contains(&photo.rel_path) && photo.rel_path != burst.best {
            fs::rename(root.join(&photo.rel_path), aside.path().join(photo.id.to_string()))?;
            update!(photo {
                moved_batch_id: batch.id
            })
            .await?;
            moved.push((photo.id, photo.group_id, photo.decision, photo.score));
        }
    }

    start_scan(&mut library).await?;
    start_regroup(&mut library).await?;

    assert_eq!(library.status, LibraryStatus::Ready);
    for (id, group_id, decision, score) in moved {
        let photo = Photo::find_or_fail(id).await?;
        assert_eq!(
            (photo.group_id, photo.decision, photo.score),
            (group_id, decision, score)
        );
        assert_eq!(photo.moved_batch_id, Some(batch.id));
        Group::find_or_fail(group_id.unwrap()).await?;
    }

    Ok(())
}

#[laravel::test]
async fn photos_in_a_folder_that_cannot_be_read_are_kept(_app: Application) -> laravel::Result<()> {
    let (_tmp, mut library, expected) = fixture_folder().await?;
    let root = PathBuf::from(&library.path);
    let locked = root.join("locked");
    fs::create_dir(&locked)?;
    fs::copy(root.join(&expected.singles[0]), locked.join("copy.jpg"))?;
    start_scan(&mut library).await?;
    let before = rows(&library).await?;

    fs::set_permissions(&locked, fs::Permissions::from_mode(0o000))?;
    let scanned = start_scan(&mut library).await;
    fs::set_permissions(&locked, fs::Permissions::from_mode(0o755))?;
    scanned?;

    assert_eq!(library.status, LibraryStatus::Ready);
    assert_eq!(library.problem_count, 1);
    assert_eq!(rows(&library).await?.len(), before.len());

    Ok(())
}

#[laravel::test]
async fn a_missing_or_forbidden_folder_is_an_error_that_keeps_the_rows(_app: Application) -> laravel::Result<()> {
    let (tmp, mut library, expected) = fixture_folder().await?;
    start_scan(&mut library).await?;
    let root = PathBuf::from(&library.path);

    fs::set_permissions(&root, fs::Permissions::from_mode(0o000))?;
    let scanned = start_scan(&mut library).await;
    fs::set_permissions(&root, fs::Permissions::from_mode(0o755))?;
    scanned?;

    assert_eq!(library.status, LibraryStatus::Error);
    assert_eq!(library.error_kind, Some(LibraryError::PermissionDenied));

    fs::rename(&root, tmp.path().join("elsewhere"))?;
    start_scan(&mut library).await?;

    assert_eq!(library.error_kind, Some(LibraryError::NotFound));
    assert!(library.error.is_some());
    assert_eq!(photos(&library).await?.len(), expected.files.len());

    Ok(())
}

#[laravel::test]
async fn scanning_a_photos_library_only_reads_it(_app: Application) -> laravel::Result<()> {
    let tmp = tempfile::tempdir()?;
    let folder = tmp.path().join("set");
    let expected = fixtures::generate(&folder)?;
    let (fake, _) = FakeLibrary::from_fixtures(&tmp.path().join("photos"), AssetTable::Asset, &folder)?;
    let mut library = add(LibraryKind::ApplePhotos, fake.root()).await?;
    let files = contents(fake.root())?;

    start_scan(&mut library).await?;

    assert_eq!(library.status, LibraryStatus::Ready, "{:?}", library.error);
    let photos = photos(&library).await?;
    assert_eq!(photos.len(), expected.files.len());
    assert!(
        photos
            .iter()
            .all(|photo| photo.asset_uuid.as_ref() == Some(&photo.source_key))
    );
    assert_eq!(groups(&library).await?.len(), expected.groups.len());
    assert_eq!(contents(fake.root())?, files, "the library was written to");
    let cache = laravel::config().section::<DataDir>().photos_db_cache();
    assert_eq!(
        fs::read_dir(cache)?.count(),
        0,
        "a copy of the database was left behind"
    );

    let database = fake.root().join("database");
    fs::set_permissions(&database, fs::Permissions::from_mode(0o000))?;
    let scanned = start_scan(&mut library).await;
    fs::set_permissions(&database, fs::Permissions::from_mode(0o755))?;
    scanned?;

    assert_eq!(library.error_kind, Some(LibraryError::PermissionDenied));
    assert!(library.error.unwrap().contains("Full Disk Access"));

    Ok(())
}

#[laravel::test]
async fn regrouping_uses_the_new_settings_without_the_files(_app: Application) -> laravel::Result<()> {
    let (tmp, mut library, expected) = fixture_folder().await?;
    start_scan(&mut library).await?;
    fs::rename(&library.path, tmp.path().join("gone"))?;

    update!(library {
        burst_gap_secs: 0_u32,
        similar_threshold: 0_u32
    })
    .await?;
    assert!(start_regroup(&mut library).await?);

    assert_eq!(library.status, LibraryStatus::Ready);
    let bursts = groups(&library).await?;
    assert!(bursts.len() < expected.groups.len(), "{bursts:?}");

    update!(library {
        burst_gap_secs: expected.burst_gap_secs,
        similar_threshold: expected.similar_threshold,
    })
    .await?;
    start_regroup(&mut library).await?;

    assert_eq!(groups(&library).await?, expected_groups(&expected));

    Ok(())
}

/// PRD S2: the endpoint the pages poll shows a scan moving while it runs.
#[laravel::test]
async fn the_status_endpoint_shows_progress_while_a_scan_runs(app: Application) -> laravel::Result<()> {
    let (_tmp, mut library, expected) = fixture_folder().await?;
    // Progress is saved every 20 photos, so several times in a library of this size.
    let root = PathBuf::from(&library.path);
    for copy in 1..4 {
        let folder = root.join(format!("copy_{copy}"));
        fs::create_dir(&folder)?;
        for file in &expected.files {
            fs::copy(root.join(&file.rel_path), folder.join(file.rel_path.replace('/', "_")))?;
        }
    }
    let total = 4 * expected.files.len() as u64;
    let url = format!("/libraries/{}/status", library.id);
    let finished = Cell::new(false);

    let scan = async {
        let scanned = start_scan(&mut library).await;
        finished.set(true);
        scanned
    };
    let poll = async {
        let mut seen = Vec::new();
        while !finished.get() {
            seen.push(app.get(url.as_str()).await.assert_ok().json());
        }
        seen
    };
    let (scanned, seen) = tokio::join!(scan, poll);

    assert!(scanned?);
    assert!(
        seen.iter().any(|progress| {
            let done = progress["progress_done"].as_u64().unwrap();
            progress["status"] == "scanning" && progress["progress_total"] == total && done > 0 && done < total
        }),
        "no progress seen in {} polls",
        seen.len()
    );
    app.get(url.as_str())
        .await
        .assert_json_path("status", "ready")
        .assert_json_path("progress_done", total)
        .assert_json_path("progress_total", total);

    Ok(())
}

fn with_a_real_queue() -> Application {
    app::testing::configure()
        .with_env("QUEUE_CONNECTION", "database")
        .create()
}

#[laravel::test(app = with_a_real_queue)]
async fn a_worker_runs_a_queued_scan(app: Application) -> laravel::Result<()> {
    let (_tmp, mut library, _) = fixture_folder().await?;

    start_scan(&mut library).await?;
    assert_eq!(library.status, LibraryStatus::Scanning);
    app.command("queue:work --stop-when-empty").await.assert_successful();

    library.refresh().await?;
    assert_eq!(library.status, LibraryStatus::Ready, "{:?}", library.error);
    app.assert_database_empty("jobs").await;
    app.assert_database_empty("failed_jobs").await;

    Ok(())
}

#[laravel::test]
async fn a_library_is_not_scanned_twice_at_once(app: Application) -> laravel::Result<()> {
    let (_tmp, mut library, _) = fixture_folder().await?;
    let queue = queue::fake();

    let lock = LibraryLock::try_acquire(library.id)?.unwrap();
    assert!(!start_scan(&mut library).await?);
    assert!(!start_regroup(&mut library).await?);
    app.job(ScanLibrary {
        library: library.clone(),
    })
    .await
    .assert_released_after(30.seconds());
    drop(lock);

    assert!(start_scan(&mut library).await?);
    assert!(!start_scan(&mut library).await?, "one is queued already");
    assert_eq!(library.status, LibraryStatus::Scanning);
    queue.assert_pushed_times::<ScanLibrary>(1);

    Ok(())
}

#[laravel::test]
async fn a_scan_whose_job_was_lost_can_be_started_again(app: Application) -> laravel::Result<()> {
    let (_tmp, mut library, _) = fixture_folder().await?;
    let queue = queue::fake();
    start_scan(&mut library).await?;
    assert!(!scanning::is_stalled(&library).await?);

    app.travel(11.minutes());

    assert!(scanning::is_stalled(&library).await?);
    assert!(start_scan(&mut library).await?);
    queue.assert_pushed_times::<ScanLibrary>(2);

    scanning::give_up(library.id).await?;
    library.refresh().await?;

    assert_eq!(library.status, LibraryStatus::Error);
    assert_eq!(library.error_kind, Some(LibraryError::Failed));

    Ok(())
}

#[laravel::test]
async fn a_job_taken_up_after_a_crash_finishes_the_scan(app: Application) -> laravel::Result<()> {
    let (_tmp, mut library, _) = fixture_folder().await?;
    update!(library {
        status: LibraryStatus::Scanning,
        progress_done: 3_u64,
        progress_total: 25_u64
    })
    .await?;

    app.job(ScanLibrary {
        library: library.clone(),
    })
    .attempt(2)
    .await
    .assert_succeeded();

    library.refresh().await?;
    assert_eq!(library.status, LibraryStatus::Ready);

    Ok(())
}

#[laravel::test]
fn only_a_server_starts_a_worker_and_it_can_be_switched_off() {
    let wanted = |line: &str, env: Env| {
        worker::is_wanted(&line.split_whitespace().map(OsString::from).collect::<Vec<_>>(), &env)
    };

    assert!(wanted("", Env::default()));
    assert!(wanted("serve --port=9000", Env::default()));
    assert!(wanted("--port 9000", Env::default()));
    assert!(wanted("-v serve", Env::default()));
    for line in ["queue:work", "migrate", "serve --help", "-v migrate"] {
        assert!(!wanted(line, Env::default()), "{line}");
    }
    assert!(!wanted("", Env::from_iter([(worker::SWITCH, "false")])));
}

async fn fixture_folder() -> laravel::Result<(TempDir, Library, Expected)> {
    let tmp = tempfile::tempdir()?;
    let root = tmp.path().join("set");
    let expected = fixtures::generate(&root)?;
    let library = add(LibraryKind::Folder, &root).await?;
    Ok((tmp, library, expected))
}

async fn add(kind: LibraryKind, root: &Path) -> laravel::Result<Library> {
    let path = fs::canonicalize(root)?.to_string_lossy().into_owned();
    create!(Library {
        kind: kind,
        path: path,
        name: "fixtures",
    })
    .await
}

async fn photos(library: &Library) -> laravel::Result<Vec<Photo>> {
    library.photos().order_by(Photo::id).get().await
}

/// What a scan that changes nothing must leave alone.
async fn rows(library: &Library) -> laravel::Result<Vec<(i64, String, Option<i64>, Decision)>> {
    Ok(photos(library)
        .await?
        .into_iter()
        .map(|photo| (photo.id, photo.rel_path, photo.group_id, photo.decision))
        .collect())
}

async fn group_ids(library: &Library) -> laravel::Result<Vec<i64>> {
    Ok(library
        .groups()
        .order_by(Group::id)
        .get()
        .await?
        .iter()
        .map(|group| group.id)
        .collect())
}

/// Each group as its best photo, its kind and its members.
async fn groups(library: &Library) -> laravel::Result<BTreeMap<String, (bool, BTreeSet<String>)>> {
    let mut found = BTreeMap::new();
    for group in library.groups().get().await? {
        let members = group.photos().get().await?;
        assert_eq!(members.len(), group.size as usize);
        let best = members
            .iter()
            .find(|photo| Some(photo.id) == group.best_photo_id)
            .unwrap();
        let burst = group.kind == GroupKind::Burst;
        found.insert(
            best.rel_path.clone(),
            (burst, members.iter().map(|photo| photo.rel_path.clone()).collect()),
        );
    }
    Ok(found)
}

fn expected_groups(expected: &Expected) -> BTreeMap<String, (bool, BTreeSet<String>)> {
    expected
        .groups
        .iter()
        .map(|group| {
            let burst = GroupKind::from(group.kind) == GroupKind::Burst;
            (group.best.clone(), (burst, group.members.iter().cloned().collect()))
        })
        .collect()
}

/// Every file below `root` and its bytes.
fn contents(root: &Path) -> laravel::Result<BTreeMap<PathBuf, Vec<u8>>> {
    let mut found = BTreeMap::new();
    let mut folders = vec![root.to_path_buf()];
    while let Some(folder) = folders.pop() {
        for entry in fs::read_dir(folder)? {
            let path = entry?.path();
            if path.is_dir() {
                folders.push(path);
            } else {
                found.insert(path.clone(), fs::read(path)?);
            }
        }
    }
    Ok(found)
}
