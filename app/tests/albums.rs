//! Apply and undo on a fake Apple Photos library, with a fake script runner. Nothing here talks to Photos.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard};

use app::actions::batches::PendingRejects;
use app::actions::scanning::start_scan;
use app::config::photos::PhotosAutomationConfig;
use app::jobs::ApplyBatch;
use app::models::{Batch, BatchError, BatchStatus, Decision, Library, LibraryKind, LibraryStatus, Photo};
use app::services::photos_automation::PhotosAutomation;
use bursthunter_engine::fixtures::{self, FakeLibrary};
use bursthunter_engine::photos_albums::{Script, ScriptOutput, ScriptRunner};
use bursthunter_engine::photos_source::AssetTable;
use laravel::model::create;
use laravel::queue;
use laravel::testing::TestResponse;
use laravel::testing::prelude::*;
use tempfile::TempDir;

#[derive(Clone, Copy, Default, PartialEq)]
enum Adding {
    #[default]
    Works,
    NothingFound,
    FirstRejectNotFound,
    /// The process dies.
    Crashes,
}

#[derive(Default)]
struct State {
    refused: bool,
    adding: Adding,
    /// Asset ids that Photos does not know, whatever `adding` says.
    unknown: BTreeSet<String>,
    /// What deleting an album answers; `deleted` if empty.
    delete_reply: &'static str,
    albums: Vec<(String, String)>,
    added: BTreeMap<String, Vec<String>>,
    deleted: Vec<String>,
    scripts: usize,
}

/// Answers the three scripts as Photos would.
#[derive(Clone, Default)]
struct FakePhotos(Arc<Mutex<State>>);

impl FakePhotos {
    fn state(&self) -> MutexGuard<'_, State> {
        self.0.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    fn added_to(&self, kind: &str) -> BTreeSet<String> {
        let state = self.state();
        let (id, _) = state.albums.iter().find(|(_, name)| name.contains(kind)).unwrap();
        state.added.get(id).into_iter().flatten().cloned().collect()
    }
}

impl ScriptRunner for FakePhotos {
    fn run(&self, script: &Script) -> io::Result<ScriptOutput> {
        let mut state = self.state();
        state.scripts += 1;
        if state.refused {
            return Ok(ScriptOutput {
                success: false,
                stdout: String::new(),
                stderr: "execution error: Not authorized to send Apple events to Photos. (-1743)\n".to_owned(),
            });
        }
        let args = script.args();
        let reply = if script.source().contains("delete theAlbum") {
            let reply = if state.delete_reply.is_empty() {
                "deleted"
            } else {
                state.delete_reply
            };
            if reply == "deleted" {
                state.deleted.push(args[0].clone());
            }
            reply.to_owned()
        } else if args[0].starts_with("BurstHunter") {
            let id = format!("ALBUM-{}/L0/040", state.albums.len());
            state.albums.push((id.clone(), args[0].clone()));
            format!("{id}\n{}", args[0])
        } else {
            let (album, assets) = (args[0].clone(), &args[1..]);
            let review = state
                .albums
                .iter()
                .any(|(id, name)| *id == album && name.contains("Review"));
            match state.adding {
                Adding::NothingFound => assets.join("\n"),
                Adding::FirstRejectNotFound if review => {
                    state.added.entry(album).or_default().extend_from_slice(&assets[1..]);
                    assets[0].clone()
                }
                Adding::Works | Adding::FirstRejectNotFound => {
                    let (gone, known): (Vec<String>, Vec<String>) =
                        assets.iter().cloned().partition(|asset| state.unknown.contains(asset));
                    state.added.entry(album).or_default().extend(known);
                    gone.join("\n")
                }
                Adding::Crashes => {
                    drop(state);
                    panic!("the fake Photos crashed");
                }
            }
        };
        Ok(ScriptOutput {
            success: true,
            stdout: format!("{reply}\n"),
            stderr: String::new(),
        })
    }
}

fn with_fake(app: &Application) -> FakePhotos {
    let photos = FakePhotos::default();
    app.swap(PhotosAutomation::new(photos.clone()));
    photos
}

#[laravel::test]
async fn tests_cannot_reach_the_real_photos_app(_app: Application) {
    assert!(!laravel::config().section::<PhotosAutomationConfig>().enabled);
}

#[laravel::test]
async fn apply_fills_two_albums_and_undo_removes_them(app: Application) -> laravel::Result<()> {
    let photos = with_fake(&app);
    let (_tmp, mut library) = scanned().await?;
    let before = contents(Path::new(&library.path))?;
    let rejects = uuids(&library, Decision::Reject).await?;
    let keepers = uuids(&library, Decision::Keep).await?;
    let size = size_of(&library, Decision::Reject).await?;

    post_apply(&app, &library).await.assert_redirect_back_without_errors();

    let batch = only_batch(&library).await?;
    assert_eq!((batch.status, batch.error_kind), (BatchStatus::Applied, None));
    assert_eq!((batch.files_moved, batch.bytes_moved), (rejects.len() as u64, size));
    assert_eq!(batch.manifest_path, None);
    assert_eq!(batch.albums.0.len(), 2);
    assert!(batch.albums.0[0].name.starts_with("BurstHunter \u{2013} Best "));
    assert!(batch.albums.0[1].name.starts_with("BurstHunter \u{2013} Review "));
    assert_eq!(photos.added_to("Review"), rejects);
    assert_eq!(photos.added_to("Best"), keepers);
    assert_eq!(marked(&library).await?, rejects);
    assert!(
        contents(Path::new(&library.path))? == before,
        "the library was written to"
    );
    app.get(format!("/libraries/{}/review", library.id))
        .await
        .assert_inertia()
        .equals("groups.total", 0)
        .equals("library.undo_batch.id", batch.id)
        .equals("library.last_batch.albums.0", batch.albums.0[0].name.as_str());

    start_scan(&mut library).await?;
    assert_eq!(marked(&library).await?, rejects);

    post_undo(&app, &batch).await.assert_redirect_back_without_errors();

    let batch = only_batch(&library).await?;
    assert_eq!((batch.status, batch.error_kind), (BatchStatus::Undone, None));
    assert_eq!(photos.state().deleted, ["ALBUM-0/L0/040", "ALBUM-1/L0/040"]);
    assert!(marked(&library).await?.is_empty());
    assert_eq!(uuids(&library, Decision::Reject).await?, rejects);
    assert!(contents(Path::new(&library.path))? == before);

    Ok(())
}

#[laravel::test]
async fn a_refused_automation_prompt_is_explained(app: Application) -> laravel::Result<()> {
    let photos = with_fake(&app);
    photos.state().refused = true;
    let (_tmp, library) = scanned().await?;

    post_apply(&app, &library).await.assert_redirect_back_without_errors();

    let batch = only_batch(&library).await?;
    assert_eq!(batch.status, BatchStatus::Partial);
    assert_eq!(batch.error_kind, Some(BatchError::NotAuthorized));
    assert!(batch.error.as_deref().is_some_and(|error| error.contains("Automation")));
    assert!(batch.albums.0.is_empty());
    assert_eq!(batch.files_moved, 0);
    assert!(marked(&library).await?.is_empty());
    assert!(!batch.is_undoable());
    assert_eq!(Library::find_or_fail(library.id).await?.status, LibraryStatus::Ready);

    Ok(())
}

#[laravel::test]
async fn another_open_library_leaves_no_albums_and_marks_nothing(app: Application) -> laravel::Result<()> {
    let photos = with_fake(&app);
    photos.state().adding = Adding::NothingFound;
    let (_tmp, library) = scanned().await?;

    post_apply(&app, &library).await.assert_redirect_back_without_errors();

    let batch = only_batch(&library).await?;
    assert_eq!(batch.status, BatchStatus::Partial);
    assert_eq!(batch.error_kind, Some(BatchError::NothingFound));
    assert!(batch.albums.0.is_empty());
    // No review album is made while no keeper is known.
    assert_eq!(photos.state().albums.len(), 1);
    assert_eq!(photos.state().deleted.len(), 1);
    assert!(marked(&library).await?.is_empty());
    assert_eq!(batch.files_moved, 0);
    assert_eq!(
        batch.files_failed as usize,
        uuids(&library, Decision::Reject).await?.len()
    );

    // Empty albums that cannot be removed stay on the batch, for undo.
    photos.state().delete_reply = "gone";
    post_apply(&app, &library).await.assert_redirect_back_without_errors();
    let batch = Batch::query().order_by(Batch::id.desc()).first_or_fail().await?;
    assert_eq!(batch.albums.0.len(), 1);
    assert!(batch.is_undoable());

    Ok(())
}

#[laravel::test]
async fn photos_that_photos_does_not_know_are_not_marked(app: Application) -> laravel::Result<()> {
    let photos = with_fake(&app);
    photos.state().adding = Adding::FirstRejectNotFound;
    let (_tmp, library) = scanned().await?;
    let rejects = uuids(&library, Decision::Reject).await?;

    post_apply(&app, &library).await.assert_redirect_back_without_errors();

    let batch = only_batch(&library).await?;
    assert_eq!(batch.status, BatchStatus::Partial);
    assert_eq!(batch.error_kind, Some(BatchError::PartlyFound));
    assert_eq!(batch.files_failed, 1);
    assert_eq!(batch.problems.0.len(), 1);
    assert_eq!(marked(&library).await?, photos.added_to("Review"));
    assert_eq!(marked(&library).await?.len(), rejects.len() - 1);
    assert!(batch.is_undoable());

    Ok(())
}

#[laravel::test]
async fn a_group_whose_keepers_photos_does_not_know_is_not_put_up_for_review(app: Application) -> laravel::Result<()> {
    let photos = with_fake(&app);
    let (_tmp, library) = scanned().await?;
    let rejects = uuids(&library, Decision::Reject).await?;
    let keeper = decided(&library, Decision::Keep).await?.remove(0);
    let group = library
        .photos()
        .filter(Photo::group_id.eq(keeper.group_id.unwrap()) & Photo::decision.eq(Decision::Reject))
        .get()
        .await?;
    let spared: BTreeSet<String> = group.into_iter().filter_map(|photo| photo.asset_uuid).collect();
    photos.state().unknown.insert(keeper.asset_uuid.clone().unwrap());

    post_apply(&app, &library).await.assert_redirect_back_without_errors();

    let expected: BTreeSet<String> = rejects.difference(&spared).cloned().collect();
    assert_eq!(photos.added_to("Review"), expected);
    assert_eq!(marked(&library).await?, expected);
    let batch = only_batch(&library).await?;
    assert_eq!(batch.status, BatchStatus::Partial);
    assert_eq!(batch.error_kind, Some(BatchError::PartlyFound));
    assert_eq!(batch.groups_skipped, 1);
    assert_eq!(batch.files_failed as usize, spared.len());
    assert_eq!(batch.problems.0.len(), spared.len());

    Ok(())
}

#[laravel::test]
async fn a_batch_whose_albums_the_user_deleted_can_be_forgotten(app: Application) -> laravel::Result<()> {
    let photos = with_fake(&app);
    let (tmp, library) = scanned().await?;
    let before = contents(Path::new(&library.path))?;
    post_apply(&app, &library).await.assert_redirect();
    let batch = only_batch(&library).await?;

    // Until an undo has looked for them, nothing says that the albums are gone.
    offered(&app, false).await;
    refused_to_forget(&app, &batch).await;

    photos.state().delete_reply = "gone";
    post_undo(&app, &batch).await.assert_redirect_back_without_errors();
    offered(&app, true).await;

    // Not while the library cannot be reached.
    let aside = tmp.path().join("unplugged");
    fs::rename(&library.path, &aside)?;
    offered(&app, false).await;
    refused_to_forget(&app, &batch).await;
    fs::rename(&aside, &library.path)?;

    let scripts = photos.state().scripts;
    app.delete(format!("/batches/{}", batch.id))
        .from("/")
        .await
        .assert_redirect_back_without_errors();

    assert_eq!(photos.state().scripts, scripts, "forgetting talked to Photos");
    assert_eq!(library.batches().count().await?, 0);
    assert!(marked(&library).await?.is_empty());
    assert_eq!(Library::find_or_fail(library.id).await?.status, LibraryStatus::Ready);
    assert!(contents(Path::new(&library.path))? == before);

    Ok(())
}

async fn offered(app: &Application, expected: bool) {
    app.get("/")
        .await
        .assert_inertia()
        .equals("libraries.0.can_forget_batch", expected);
}

async fn refused_to_forget(app: &Application, batch: &Batch) {
    app.delete(format!("/batches/{}", batch.id))
        .header("accept", "application/json")
        .await
        .assert_unprocessable()
        .assert_invalid(&["forget"]);
}

#[laravel::test]
async fn albums_that_are_not_found_keep_the_batch_undoable(app: Application) -> laravel::Result<()> {
    let photos = with_fake(&app);
    let (_tmp, library) = scanned().await?;
    post_apply(&app, &library).await.assert_redirect();
    let batch = only_batch(&library).await?;
    let rejects = marked(&library).await?;

    photos.state().delete_reply = "gone";
    post_undo(&app, &batch).await.assert_redirect_back_without_errors();

    let batch = only_batch(&library).await?;
    assert_eq!(batch.status, BatchStatus::Partial);
    assert_eq!(batch.error_kind, Some(BatchError::AlbumsGone));
    assert_eq!(batch.albums.0.len(), 2);
    assert!(batch.is_undoable());
    assert_eq!(marked(&library).await?, rejects);
    assert_eq!(Library::find_or_fail(library.id).await?.status, LibraryStatus::Ready);

    photos.state().delete_reply = "";
    post_undo(&app, &batch).await.assert_redirect_back_without_errors();

    assert_eq!(only_batch(&library).await?.status, BatchStatus::Undone);
    assert!(marked(&library).await?.is_empty());

    Ok(())
}

#[laravel::test]
async fn an_album_is_on_record_before_anything_is_added_to_it(app: Application) -> laravel::Result<()> {
    let photos = with_fake(&app);
    photos.state().adding = Adding::Crashes;
    let (_tmp, library) = scanned().await?;
    let queue = queue::fake();
    post_apply(&app, &library).await.assert_redirect();
    let batch = only_batch(&library).await?;

    app.job(ApplyBatch { batch: batch.clone() }).await.assert_failed();

    let batch = only_batch(&library).await?;
    assert_eq!(batch.status, BatchStatus::Applying);
    assert_eq!(batch.albums.0.len(), 1);

    // Taken up again: it only records what happened.
    let scripts = photos.state().scripts;
    app.job(ApplyBatch { batch }).attempt(2).await.assert_succeeded();

    assert_eq!(photos.state().scripts, scripts);
    let batch = only_batch(&library).await?;
    assert_eq!(batch.status, BatchStatus::Partial);
    assert_eq!(batch.error_kind, Some(BatchError::Interrupted));
    assert!(batch.is_undoable());
    assert!(marked(&library).await?.is_empty());
    queue.assert_pushed_times::<ApplyBatch>(1);

    Ok(())
}

async fn post_apply(app: &Application, library: &Library) -> TestResponse {
    let pending = PendingRejects::of(library.id).await.unwrap();
    app.post(format!("/libraries/{}/apply", library.id))
        .form([("rejects_fingerprint", pending.fingerprint.as_str())])
        .from("/")
        .await
}

async fn post_undo(app: &Application, batch: &Batch) -> TestResponse {
    app.post(format!("/batches/{}/undo", batch.id)).from("/").await
}

/// A fake library holding the fixture photos, scanned.
async fn scanned() -> laravel::Result<(TempDir, Library)> {
    let tmp = tempfile::tempdir()?;
    let folder = tmp.path().join("set");
    fixtures::generate(&folder)?;
    let (fake, _) = FakeLibrary::from_fixtures(tmp.path(), AssetTable::Asset, &folder)?;
    let mut library = create!(Library {
        kind: LibraryKind::ApplePhotos,
        path: fs::canonicalize(fake.root())?.to_string_lossy().into_owned(),
        name: "fake",
    })
    .await?;
    start_scan(&mut library).await?;
    assert_eq!(library.status, LibraryStatus::Ready);
    Ok((tmp, library))
}

async fn only_batch(library: &Library) -> laravel::Result<Batch> {
    assert_eq!(library.batches().count().await?, 1);
    library.batches().first_or_fail().await
}

async fn decided(library: &Library, decision: Decision) -> laravel::Result<Vec<Photo>> {
    library.photos().filter(Photo::decision.eq(decision)).get().await
}

async fn uuids(library: &Library, decision: Decision) -> laravel::Result<BTreeSet<String>> {
    let photos = decided(library, decision).await?;
    assert!(!photos.is_empty());
    Ok(photos.into_iter().filter_map(|photo| photo.asset_uuid).collect())
}

async fn size_of(library: &Library, decision: Decision) -> laravel::Result<u64> {
    Ok(decided(library, decision)
        .await?
        .iter()
        .map(|photo| photo.size_bytes)
        .sum())
}

/// UUIDs of the photos marked as dealt with by a batch.
async fn marked(library: &Library) -> laravel::Result<BTreeSet<String>> {
    let photos = library
        .photos()
        .filter(Photo::moved_batch_id.is_not_null())
        .get()
        .await?;
    Ok(photos.into_iter().filter_map(|photo| photo.asset_uuid).collect())
}

/// Every file of the library. The database's shared memory file changes when it is merely read.
fn contents(root: &Path) -> laravel::Result<BTreeMap<PathBuf, Vec<u8>>> {
    let mut found = BTreeMap::new();
    let mut folders = vec![root.to_path_buf()];
    while let Some(folder) = folders.pop() {
        for entry in fs::read_dir(folder)? {
            let path = entry?.path();
            if path.is_dir() {
                folders.push(path);
            } else if !path.to_string_lossy().ends_with("-shm") {
                found.insert(path.clone(), fs::read(path)?);
            }
        }
    }
    Ok(found)
}
