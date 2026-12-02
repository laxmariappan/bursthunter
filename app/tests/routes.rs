//! The routes of PRD §6, apart from apply, undo and the images.

use std::fs;
use std::os::unix::fs::{PermissionsExt, symlink};
use std::path::{Path, PathBuf};

use app::actions::scanning::{LibraryLock, start_scan};
use app::config::data::DataDir;
use app::jobs::{RegroupLibrary, ScanLibrary};
use app::models::{Batch, Decision, Group, Library, LibraryKind, LibraryStatus, Photo};
use bursthunter_engine::fixtures::{self, Expected, FakeLibrary};
use bursthunter_engine::photos_source::AssetTable;
use laravel::model::{create, update};
use laravel::queue;
use laravel::testing::TestResponse;
use laravel::testing::prelude::*;
use serde_json::Value;
use tempfile::TempDir;

fn with_a_home() -> Application {
    app::testing::configure().with_env("HOME", "/nonexistent/home").create()
}

#[laravel::test(app = with_a_home)]
async fn home_starts_empty_and_suggests_the_photos_library(app: Application) {
    app.get("/")
        .await
        .assert_ok()
        .assert_inertia()
        .component("Home")
        .has_count("libraries", 0)
        .equals(
            "default_photos_path",
            "/nonexistent/home/Pictures/Photos Library.photoslibrary",
        );
}

#[laravel::test]
async fn home_lists_libraries_with_their_stats(app: Application) -> laravel::Result<()> {
    let (_tmp, library, expected) = scanned().await?;
    let rejects = Photo::query()
        .filter(Photo::decision.eq(Decision::Reject))
        .get()
        .await?;
    let bytes: u64 = rejects.iter().map(|photo| photo.size_bytes).sum();

    app.get("/")
        .await
        .assert_ok()
        .assert_inertia()
        .has_count("libraries", 1)
        .equals("libraries.0.id", library.id)
        .equals("libraries.0.status", "ready")
        .equals("libraries.0.kind", "folder")
        .equals("libraries.0.stalled", false)
        .equals("libraries.0.stats.photos", expected.files.len())
        .equals("libraries.0.stats.groups", expected.groups.len())
        .equals("libraries.0.stats.rejects_pending", rejects.len())
        .equals("libraries.0.stats.reclaimable_bytes", bytes);

    Ok(())
}

#[laravel::test]
async fn a_folder_is_added_under_its_canonical_path(app: Application) -> laravel::Result<()> {
    let tmp = tempfile::tempdir()?;
    let folder = tmp.path().join("holiday");
    fs::create_dir(&folder)?;
    let link = tmp.path().join("link");
    symlink(&folder, &link)?;
    let typed = format!("  {}/../link/  ", folder.display());

    app.post("/libraries")
        .form([("kind", "folder"), ("path", typed.as_str())])
        .await
        .assert_redirect_to("/")
        .assert_valid(&[]);

    let library = Library::query().first_or_fail().await?;
    assert_eq!(library.path, canonical(&folder)?);
    assert_eq!(library.name, "holiday");
    assert_eq!(library.kind, LibraryKind::Folder);
    assert_eq!(library.status, LibraryStatus::Idle);

    for again in [&folder, &link] {
        refused(&app, "folder", again, "added already").await;
    }
    app.assert_database_count("libraries", 1).await;

    Ok(())
}

#[laravel::test]
async fn paths_that_are_not_usable_folders_are_refused(app: Application) -> laravel::Result<()> {
    let tmp = tempfile::tempdir()?;
    let file = tmp.path().join("photo.jpg");
    fs::write(&file, b"x")?;
    let package = tmp.path().join("Mine.photoslibrary");
    fs::create_dir_all(package.join("originals"))?;
    let sneaky = tmp.path().join("sneaky");
    symlink(package.join("originals"), &sneaky)?;
    let data = fs::canonicalize(laravel::config().section::<DataDir>().root())?;

    refused(&app, "folder", Path::new("relative/folder"), "full path").await;
    refused(&app, "folder", Path::new("~/Pictures"), "full path").await;
    refused(&app, "folder", &tmp.path().join("missing"), "nothing at this path").await;
    refused(&app, "folder", &file, "not a folder").await;
    refused(&app, "folder", &package, "part of a Photos library").await;
    refused(&app, "folder", &sneaky, "part of a Photos library").await;
    refused(&app, "folder", &data, "own data").await;
    refused(&app, "folder", &data.join("thumbs"), "own data").await;
    refused(&app, "folder", data.parent().unwrap(), "own data").await;
    refused(&app, "folder", Path::new("/"), "own data").await;
    refused(&app, "apple_photos", tmp.path(), "not a Photos library").await;
    refused(&app, "apple_photos", &package, "not a Photos library").await;

    app.post("/libraries")
        .json(json!({ "kind": "folder", "path": "" }))
        .await
        .assert_unprocessable()
        .assert_invalid(&["path"]);
    app.post("/libraries")
        .json(json!({ "kind": "cloud", "path": "/tmp" }))
        .await
        .assert_unprocessable()
        .assert_invalid(&["kind"]);
    app.post("/libraries")
        .from("/")
        .form([("kind", "folder"), ("path", "relative")])
        .await
        .assert_redirect_back_with_errors(&["path"]);
    app.assert_database_count("libraries", 0).await;

    Ok(())
}

#[laravel::test]
async fn a_forbidden_path_is_told_apart(app: Application) -> laravel::Result<()> {
    let tmp = tempfile::tempdir()?;
    let locked = tmp.path().join("locked");
    fs::create_dir(&locked)?;
    let fake = FakeLibrary::from_fixtures(&tmp.path().join("photos"), AssetTable::Asset, &fixture_set(&tmp)?)?.0;
    let database = fake.root().join("database");

    for (kind, path, closed, message) in [
        (
            "folder",
            locked.as_path(),
            locked.as_path(),
            "may not read this library",
        ),
        ("apple_photos", fake.root(), database.as_path(), "Full Disk Access"),
    ] {
        fs::set_permissions(closed, fs::Permissions::from_mode(0o000))?;
        let response = add(&app, kind, path).await;
        fs::set_permissions(closed, fs::Permissions::from_mode(0o755))?;

        response
            .assert_unprocessable()
            .assert_invalid_messages(&[("path", message), ("permission_denied", message)]);
    }
    app.assert_database_count("libraries", 0).await;

    Ok(())
}

#[laravel::test]
async fn a_photos_library_is_added_without_touching_it(app: Application) -> laravel::Result<()> {
    let tmp = tempfile::tempdir()?;
    let fake = FakeLibrary::from_fixtures(&tmp.path().join("photos"), AssetTable::Asset, &fixture_set(&tmp)?)?.0;
    let before = fs::read_dir(fake.root().join("database"))?.count();

    add(&app, "apple_photos", fake.root()).await.assert_redirect_to("/");

    let library = Library::query().first_or_fail().await?;
    assert_eq!(library.kind, LibraryKind::ApplePhotos);
    assert_eq!(library.path, canonical(fake.root())?);
    assert_eq!(library.name, "Fake");
    assert_eq!(fs::read_dir(fake.root().join("database"))?.count(), before);

    Ok(())
}

#[laravel::test]
async fn a_scan_is_queued_once(app: Application) -> laravel::Result<()> {
    let library = Library::factory().create().await?;
    let queue = queue::fake();
    let url = format!("/libraries/{}/scan", library.id);

    app.post(&url).from("/").await.assert_redirect_back_without_errors();
    app.post(&url).from("/").await.assert_redirect_back_without_errors();

    queue.assert_pushed_times::<ScanLibrary>(1);
    assert_eq!(Library::find_or_fail(library.id).await?.status, LibraryStatus::Scanning);
    app.post("/libraries/999999/scan").await.assert_not_found();

    Ok(())
}

#[laravel::test]
async fn cross_site_requests_cannot_start_a_scan(app: Application) -> laravel::Result<()> {
    let library = Library::factory().create().await?;
    let queue = queue::fake();

    app.post(format!("/libraries/{}/scan", library.id))
        .header("sec-fetch-site", "cross-site")
        .await
        .assert_status(419);

    queue.assert_nothing_pushed();

    Ok(())
}

#[laravel::test]
async fn status_reports_progress_as_json(app: Application) -> laravel::Result<()> {
    let mut library = Library::factory().create().await?;
    update!(library {
        status: LibraryStatus::Scanning,
        progress_done: 20_u64,
        progress_total: 50_u64
    })
    .await?;

    app.get(format!("/libraries/{}/status", library.id))
        .await
        .assert_ok()
        .assert_json(json!({
            "id": library.id,
            "status": "scanning",
            "progress_done": 20,
            "progress_total": 50,
            "error": null,
            "error_kind": null,
            "stalled": false,
        }));
    app.get("/libraries/999999/status").await.assert_not_found();

    Ok(())
}

#[laravel::test]
async fn review_lists_the_groups_with_their_photos(app: Application) -> laravel::Result<()> {
    let (_tmp, library, expected) = scanned().await?;
    let url = format!("/libraries/{}/review", library.id);

    let page = app.get(&url).await.assert_ok().assert_inertia();
    page.component("Review")
        .equals("library.id", library.id)
        .equals("library.stats.groups", expected.groups.len())
        .equals("groups.total", expected.groups.len())
        .equals("groups.current_page", 1)
        .equals("groups.path", url.as_str())
        .satisfies("groups.data", |groups: Vec<Value>| {
            let mut found: Vec<(Vec<String>, String)> = groups.iter().map(members_and_best).collect();
            found.sort();
            let mut wanted: Vec<(Vec<String>, String)> = expected
                .groups
                .iter()
                .map(|group| {
                    let mut members: Vec<String> = group.members.iter().map(|path| file_name(path)).collect();
                    members.sort();
                    (members, file_name(&group.best))
                })
                .collect();
            wanted.sort();
            found == wanted
        });
    let photo = Photo::query()
        .filter(Photo::group_id.is_not_null())
        .order_by(Photo::id)
        .first_or_fail()
        .await?;
    page.satisfies("groups.data", |groups: Vec<Value>| {
        let shown = groups
            .iter()
            .flat_map(|group| group["photos"].as_array().unwrap())
            .find(|shown| shown["id"] == photo.id)
            .unwrap();
        shown["thumb_url"] == format!("/photos/{}/thumb", photo.id)
            && shown["full_url"] == format!("/photos/{}/full", photo.id)
            && shown["width"] == photo.width
            && shown["height"] == photo.height
            && shown["score"].is_number()
            && shown["sharpness"].is_number()
            && shown.get("signature").is_none()
    });
    app.get("/libraries/999999/review").await.assert_not_found();

    Ok(())
}

#[laravel::test]
async fn review_is_paginated_and_leaves_out_what_was_moved(app: Application) -> laravel::Result<()> {
    let library = Library::factory().create().await?;
    for _ in 0..21 {
        group_of(&library, 2).await?;
    }
    let batch = create!(Batch { library: &library }).await?;
    // One of three moved: still two to choose between. One of two moved: nothing left to review.
    for size in [3, 2] {
        let (_, mut photos) = group_of(&library, size).await?;
        update!(photos[0] {
            moved_batch_id: batch.id
        })
        .await?;
    }
    let url = format!("/libraries/{}/review", library.id);

    app.get(&url)
        .await
        .assert_inertia()
        .equals("groups.total", 22)
        .has_count("groups.data", 20)
        .equals("groups.next_page_url", format!("{url}?page=2"));
    app.get(format!("{url}?page=2"))
        .await
        .assert_inertia()
        .has_count("groups.data", 2)
        .has_count("groups.data.1.photos", 2);

    Ok(())
}

#[laravel::test]
async fn a_photo_can_be_kept_or_rejected(app: Application) -> laravel::Result<()> {
    let library = Library::factory().create().await?;
    let (_, photos) = group_of(&library, 2).await?;
    let url = format!("/photos/{}/decision", photos[0].id);

    for (choice, decision) in [("reject", Decision::Reject), ("keep", Decision::Keep)] {
        app.post(&url)
            .from("/")
            .form([("decision", choice)])
            .await
            .assert_redirect_back_without_errors();
        assert_eq!(Photo::find_or_fail(photos[0].id).await?.decision, decision);
    }
    for body in [
        json!({}),
        json!({ "decision": "none" }),
        json!({ "decision": "delete" }),
    ] {
        app.post(&url)
            .json(body)
            .await
            .assert_unprocessable()
            .assert_invalid(&["decision"]);
    }
    app.post("/photos/999999/decision")
        .json(json!({ "decision": "keep" }))
        .await
        .assert_not_found();

    Ok(())
}

#[laravel::test]
async fn only_photos_up_for_review_can_be_decided(app: Application) -> laravel::Result<()> {
    let library = Library::factory().create().await?;
    let alone = Photo::factory().for_(Photo::library, &library).create().await?;
    let batch = create!(Batch { library: &library }).await?;
    let (_, mut photos) = group_of(&library, 3).await?;
    update!(photos[0] {
        moved_batch_id: batch.id
    })
    .await?;

    for photo in [&alone, &photos[0]] {
        app.post(format!("/photos/{}/decision", photo.id))
            .json(json!({ "decision": "reject" }))
            .await
            .assert_unprocessable()
            .assert_invalid(&["decision"]);
        assert_eq!(Photo::find_or_fail(photo.id).await?.decision, photo.decision);
    }

    Ok(())
}

#[laravel::test]
async fn a_group_is_decided_at_once(app: Application) -> laravel::Result<()> {
    let library = Library::factory().create().await?;
    let (group, photos) = group_of(&library, 3).await?;
    let (_, others) = group_of(&library, 2).await?;
    let url = format!("/groups/{}/decision", group.id);
    let ids: Vec<i64> = photos.iter().map(|photo| photo.id).collect();
    let decide = async |body: Value| {
        app.post(&url).json(body).await.assert_redirect();
        decisions(&ids).await
    };
    use Decision::{Keep, Reject};

    // The best shot is the second one.
    assert_eq!(decide(json!({ "action": "keep_all" })).await?, [Keep, Keep, Keep]);
    assert_eq!(
        decide(json!({ "action": "reject_others" })).await?,
        [Reject, Keep, Reject]
    );
    assert_eq!(
        decide(json!({ "action": "reject_others", "keeper_id": ids[2] })).await?,
        [Reject, Reject, Keep]
    );
    assert_eq!(
        decide(json!({ "action": "reject_others" })).await?,
        [Reject, Reject, Keep],
        "the only photo marked to keep stays the keeper"
    );

    for body in [
        json!({ "action": "reject_others", "keeper_id": others[0].id }),
        json!({ "action": "reject_others", "keeper_id": 999_999 }),
    ] {
        app.post(&url)
            .json(body)
            .await
            .assert_unprocessable()
            .assert_invalid(&["keeper_id"]);
    }
    app.post(&url)
        .json(json!({ "action": "delete" }))
        .await
        .assert_unprocessable()
        .assert_invalid(&["action"]);
    app.post("/groups/999999/decision")
        .json(json!({ "action": "keep_all" }))
        .await
        .assert_not_found();
    assert_eq!(decisions(&ids).await?, [Reject, Reject, Keep]);
    let untouched: Vec<i64> = others.iter().map(|photo| photo.id).collect();
    assert_eq!(decisions(&untouched).await?, [Keep, Keep]);

    Ok(())
}

#[laravel::test]
async fn new_settings_regroup_the_library(app: Application) -> laravel::Result<()> {
    let (_tmp, library, expected) = scanned().await?;
    let url = format!("/libraries/{}/settings", library.id);

    app.patch(&url)
        .from("/")
        .form([("burst_gap_secs", "0"), ("similar_threshold", "0")])
        .await
        .assert_redirect_back_without_errors();

    let library = Library::find_or_fail(library.id).await?;
    assert_eq!((library.burst_gap_secs, library.similar_threshold), (0, 0));
    assert_eq!(library.status, LibraryStatus::Ready);
    assert!(library.groups().count().await? < expected.groups.len() as u64);

    Ok(())
}

#[laravel::test]
async fn settings_are_validated_and_wait_for_a_busy_library(app: Application) -> laravel::Result<()> {
    let library = Library::factory().create().await?;
    let url = format!("/libraries/{}/settings", library.id);
    let queue = queue::fake();

    app.patch(&url)
        .json(json!({ "burst_gap_secs": 3601, "similar_threshold": 65 }))
        .await
        .assert_unprocessable()
        .assert_invalid(&["burst_gap_secs", "similar_threshold"]);
    app.patch(&url)
        .json(json!({ "burst_gap_secs": -1 }))
        .await
        .assert_unprocessable()
        .assert_invalid(&["burst_gap_secs", "similar_threshold"]);

    // Nothing scanned yet: saved, and nothing to regroup.
    app.patch(&url)
        .json(json!({ "burst_gap_secs": 5, "similar_threshold": 12 }))
        .await
        .assert_redirect();
    queue.assert_nothing_pushed();
    assert_eq!(Library::find_or_fail(library.id).await?.burst_gap_secs, 5);

    let mut scanning = Library::find_or_fail(library.id).await?;
    start_scan(&mut scanning).await?;
    app.patch(&url)
        .json(json!({ "burst_gap_secs": 9, "similar_threshold": 9 }))
        .await
        .assert_unprocessable()
        .assert_invalid(&["library"]);
    assert_eq!(Library::find_or_fail(library.id).await?.burst_gap_secs, 5);
    queue.assert_pushed_times::<RegroupLibrary>(0);
    assert!(LibraryLock::try_acquire(library.id)?.is_some());

    app.patch("/libraries/999999/settings")
        .json(json!({ "burst_gap_secs": 1, "similar_threshold": 1 }))
        .await
        .assert_not_found();

    Ok(())
}

async fn add(app: &Application, kind: &str, path: &Path) -> TestResponse {
    app.post("/libraries")
        .json(json!({ "kind": kind, "path": path.to_str() }))
        .await
}

async fn refused(app: &Application, kind: &str, path: &Path, message: &str) {
    add(app, kind, path)
        .await
        .assert_unprocessable()
        .assert_invalid_messages(&[("path", message)])
        .assert_valid(&["permission_denied"]);
}

fn fixture_set(tmp: &TempDir) -> laravel::Result<PathBuf> {
    let folder = tmp.path().join("set");
    fixtures::generate(&folder)?;
    Ok(folder)
}

async fn scanned() -> laravel::Result<(TempDir, Library, Expected)> {
    let tmp = tempfile::tempdir()?;
    let root = tmp.path().join("set");
    let expected = fixtures::generate(&root)?;
    let mut library = create!(Library {
        kind: LibraryKind::Folder,
        path: canonical(&root)?,
        name: "fixtures",
    })
    .await?;
    start_scan(&mut library).await?;
    Ok((tmp, library, expected))
}

/// Rows only. All are marked to keep, and the second photo is the best one.
async fn group_of(library: &Library, size: u32) -> laravel::Result<(Group, Vec<Photo>)> {
    let mut group = Group::factory().for_(Group::library, library).create().await?;
    let mut photos = Vec::new();
    for _ in 0..size {
        let mut photo = Photo::factory().for_(Photo::library, library).create().await?;
        update!(photo {
            group_id: group.id,
            score: 50.0,
            decision: Decision::Keep
        })
        .await?;
        photos.push(photo);
    }
    update!(group {
        size: size,
        best_photo_id: photos[1].id
    })
    .await?;
    Ok((group, photos))
}

async fn decisions(ids: &[i64]) -> laravel::Result<Vec<Decision>> {
    let photos = Photo::query()
        .filter(Photo::id.is_in(ids))
        .order_by(Photo::id)
        .get()
        .await?;
    Ok(photos.iter().map(|photo| photo.decision).collect())
}

fn members_and_best(group: &Value) -> (Vec<String>, String) {
    let photos = group["photos"].as_array().unwrap();
    let name = |photo: &Value| photo["name"].as_str().unwrap().to_owned();
    let mut members: Vec<String> = photos.iter().map(name).collect();
    members.sort();
    let best = photos.iter().find(|photo| photo["is_best"] == true).map(name).unwrap();
    (members, best)
}

fn file_name(path: &str) -> String {
    Path::new(path).file_name().unwrap().to_string_lossy().into_owned()
}

fn canonical(path: &Path) -> laravel::Result<String> {
    Ok(fs::canonicalize(path)?.to_string_lossy().into_owned())
}
