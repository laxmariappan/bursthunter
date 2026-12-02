//! Apply and undo on folder libraries made of generated fixtures. Apple Photos is in `albums.rs`.

use std::collections::BTreeMap;
use std::fs;
use std::os::unix::fs::{PermissionsExt, symlink};
use std::path::{Path, PathBuf};

use app::actions::batches::PendingRejects;
use app::actions::scanning::{self, LibraryLock, start_regroup, start_scan};
use app::jobs::{ApplyBatch, ScanLibrary, UndoBatch};
use app::models::{
    Batch, BatchError, BatchStatus, Decision, Group, Library, LibraryKind, LibraryStatus, Photo, Problem,
};
use bursthunter_engine::apply::{self, Reject};
use bursthunter_engine::fixtures::{self, Expected};
use bursthunter_engine::scan::REVIEW_DIR;
use laravel::db;
use laravel::model::{create, update};
use laravel::queue;
use laravel::testing::TestResponse;
use laravel::testing::prelude::*;
use laravel::time::ToSpan;
use serde_json::Value;
use tempfile::TempDir;

const BUSY: &str = "This library is being worked on. Try again when it has finished.";
const CHANGED: &str = "Your rejects have changed since this page showed them, so nothing was done. Check them, \
                       then confirm again.";
const NOT_LOST: &str = "This batch cannot be forgotten, because BurstHunter cannot tell that there is nothing left to \
                        undo. If the library is on an external drive, connect it. Then try Undo.";

#[laravel::test]
async fn apply_moves_the_rejects_and_undo_restores_every_byte(app: Application) -> laravel::Result<()> {
    let (_tmp, mut library, expected) = scanned().await?;
    let root = PathBuf::from(&library.path);
    let before = contents(&root)?;
    let rejects = expected_rejects(&expected);
    let size: u64 = rejects.iter().map(|path| before[path].len() as u64).sum();
    let decided = rows(&library).await?;

    post_apply(&app, &library).await.assert_redirect_back_without_errors();

    let batch = only_batch(&library).await?;
    assert_eq!(batch.status, BatchStatus::Applied);
    assert_eq!((batch.files_moved, batch.bytes_moved), (rejects.len() as u64, size));
    assert_eq!((batch.files_failed, batch.groups_skipped, &batch.error), (0, 0, &None));
    let manifest = PathBuf::from(batch.manifest_path.clone().unwrap());
    assert!(manifest.is_file());
    let folder = manifest.parent().unwrap();
    for (path, bytes) in &before {
        if rejects.contains(path) {
            assert!(!root.join(path).exists(), "{path} is still there");
            assert_eq!(&fs::read(folder.join(path))?, bytes, "{path}");
        } else {
            assert_eq!(&fs::read(root.join(path))?, bytes, "{path}");
        }
    }
    assert_eq!(moved(&library).await?, rejects);
    library.refresh().await?;
    assert_eq!(library.status, LibraryStatus::Ready);

    app.get(review(&library))
        .await
        .assert_inertia()
        .equals("groups.total", 0)
        .equals("library.stats.rejects_pending", 0)
        .equals("library.last_batch.files_moved", rejects.len())
        .equals("library.last_batch.bytes_moved", size)
        .equals("library.last_batch.status", "applied")
        .equals("library.undo_batch.id", batch.id);

    // A re-scan leaves the moved photos alone.
    let applied = rows(&library).await?;
    start_scan(&mut library).await?;
    assert_eq!(rows(&library).await?, applied);
    assert_eq!(library.progress_total, 0);

    post_undo(&app, &batch).await.assert_redirect_back_without_errors();

    let batch = only_batch(&library).await?;
    assert_eq!(batch.status, BatchStatus::Undone);
    assert!(batch.undone_at.is_some());
    assert_eq!((&batch.error, batch.error_kind), (&None, None));
    let mut after = contents(&root)?;
    after.retain(|path, _| !path.starts_with(REVIEW_DIR));
    assert!(after == before, "the photos are not as they were");
    assert!(moved(&library).await?.is_empty());
    assert_eq!(
        rows(&library).await?,
        decided,
        "decisions and groups survive the round trip"
    );
    library.refresh().await?;
    assert_eq!(library.status, LibraryStatus::Ready);

    start_scan(&mut library).await?;
    assert_eq!(library.progress_total, 0, "nothing needed analysing again");
    assert_eq!(rows(&library).await?, decided);

    app.get(review(&library))
        .await
        .assert_inertia()
        .equals("library.undo_batch", Value::Null)
        .equals("library.last_batch.status", "undone");
    app.get("/")
        .await
        .assert_inertia()
        .equals("libraries.0.last_batch.id", batch.id);

    refused(
        post_undo(&app, &batch).await,
        "undo",
        "There is nothing to undo in this batch.",
    );

    Ok(())
}

#[laravel::test]
async fn only_one_apply_runs_and_the_library_is_closed_until_it_has(app: Application) -> laravel::Result<()> {
    let (_tmp, mut library, expected) = scanned().await?;
    let root = PathBuf::from(&library.path);
    let before = contents(&root)?;
    let queue = queue::fake();

    post_apply(&app, &library).await.assert_redirect_back_without_errors();
    refused(post_apply(&app, &library).await, "apply", BUSY);

    queue.assert_pushed_times::<ApplyBatch>(1);
    let batch = only_batch(&library).await?;
    assert_eq!(batch.status, BatchStatus::Applying);
    library.refresh().await?;
    assert_eq!(library.status, LibraryStatus::Applying);
    assert!(contents(&root)? == before, "the request itself moved something");

    let photo = Photo::query()
        .filter(Photo::decision.eq(Decision::Reject))
        .first_or_fail()
        .await?;
    app.post(format!("/photos/{}/decision", photo.id))
        .json(json!({ "decision": "keep" }))
        .await
        .assert_unprocessable()
        .assert_invalid(&["decision"]);
    for action in ["keep_all", "reject_others"] {
        app.post(format!("/groups/{}/decision", photo.group_id.unwrap()))
            .json(json!({ "action": action }))
            .await
            .assert_unprocessable()
            .assert_invalid(&["action"]);
    }
    assert_eq!(Photo::find_or_fail(photo.id).await?.decision, Decision::Reject);
    app.patch(format!("/libraries/{}/settings", library.id))
        .json(json!({ "burst_gap_secs": 1, "similar_threshold": 1 }))
        .await
        .assert_unprocessable()
        .assert_invalid(&["library"]);
    assert!(!start_scan(&mut library).await?);
    // A scan job left over from before must not take the library from the apply.
    app.job(ScanLibrary {
        library: library.clone(),
    })
    .await
    .assert_deleted();

    // While another process works on the library, the job waits.
    let lock = LibraryLock::try_acquire(library.id)?.unwrap();
    app.job(ApplyBatch { batch: batch.clone() }).await.assert_released();
    refused(post_apply(&app, &library).await, "apply", BUSY);
    drop(lock);

    app.job(ApplyBatch { batch: batch.clone() }).await.assert_succeeded();
    let rejects = expected_rejects(&expected);
    assert_eq!(moved(&library).await?, rejects);
    let after = contents(&root)?;

    // The same job again, and the same request again.
    app.job(ApplyBatch { batch: batch.clone() }).await.assert_succeeded();
    refused(
        post_apply(&app, &library).await,
        "apply",
        "Nothing is marked to reject.",
    );
    assert!(contents(&root)? == after);
    assert_eq!(only_batch(&library).await?.files_moved, rejects.len() as u64);

    post_undo(&app, &batch).await.assert_redirect_back_without_errors();
    refused(post_undo(&app, &batch).await, "undo", BUSY);
    refused(post_apply(&app, &library).await, "apply", BUSY);
    queue.assert_pushed_times::<UndoBatch>(1);
    assert!(contents(&root)? == after, "the request itself moved something");
    app.job(UndoBatch { batch: batch.clone() }).await.assert_succeeded();
    app.job(UndoBatch { batch }).await.assert_succeeded();
    assert!(moved(&library).await?.is_empty());

    Ok(())
}

#[laravel::test]
async fn a_tab_that_is_behind_cannot_apply_what_it_does_not_show(app: Application) -> laravel::Result<()> {
    let (_tmp, library, expected) = scanned().await?;
    let root = PathBuf::from(&library.path);
    let before = contents(&root)?;
    let groups: Vec<i64> = library.groups().order_by(Group::id).pluck(Group::id).await?;
    for group in &groups[1..] {
        decide_group(&app, *group, "keep_all").await;
    }
    // Tab A shows the rejects of one group. Tab B then rejects in every other one.
    let (few, stale) = shown(&app, "/", "libraries.0").await;
    for group in &groups[1..] {
        decide_group(&app, *group, "reject_others").await;
    }

    refused(confirm(&app, &library, &stale).await, "apply", CHANGED);

    assert!(contents(&root)? == before, "a refused apply moved something");
    assert_eq!(Batch::query().count().await?, 0);
    assert_eq!(Library::find_or_fail(library.id).await?.status, LibraryStatus::Ready);
    let (all, fresh) = shown(&app, &review(&library), "library").await;
    assert_eq!(all, expected_rejects(&expected).len() as u64);
    assert!(few < all);
    assert_ne!(fresh, stale);

    confirm(&app, &library, &fresh)
        .await
        .assert_redirect_back_without_errors();
    assert_eq!(moved(&library).await?, expected_rejects(&expected));

    Ok(())
}

#[laravel::test]
async fn swapped_decisions_are_noticed_though_the_count_is_the_same(app: Application) -> laravel::Result<()> {
    let (_tmp, library, expected) = scanned().await?;
    let root = PathBuf::from(&library.path);
    let before = contents(&root)?;
    let group = &expected.groups[0];
    let other = group.members.iter().find(|path| **path != group.best).unwrap();
    let (count, stale) = shown(&app, &review(&library), "library").await;

    for (path, decision) in [(&group.best, "reject"), (other, "keep")] {
        app.post(format!("/photos/{}/decision", photo(path).await?.id))
            .json(json!({ "decision": decision }))
            .from("/")
            .await
            .assert_redirect_back_without_errors();
    }

    let (now, fresh) = shown(&app, &review(&library), "library").await;
    assert_eq!(now, count);
    assert_ne!(fresh, stale);
    refused(confirm(&app, &library, &stale).await, "apply", CHANGED);
    assert!(contents(&root)? == before);
    assert_eq!(Batch::query().count().await?, 0);

    // A browser's form post comes back to the page it was on, with the message.
    app.post(format!("/libraries/{}/apply", library.id))
        .form([("rejects_fingerprint", stale.as_str())])
        .from("/")
        .follow_redirects()
        .await
        .assert_inertia()
        .equals("errors.apply", CHANGED)
        .equals("libraries.0.stats.rejects_fingerprint", fresh.as_str());

    app.post(format!("/libraries/{}/apply", library.id))
        .json(json!({}))
        .await
        .assert_unprocessable()
        .assert_invalid(&["rejects_fingerprint"]);
    assert_eq!(Batch::query().count().await?, 0);

    Ok(())
}

#[laravel::test]
async fn a_queued_apply_moves_nothing_if_the_rejects_are_no_longer_those_confirmed(
    app: Application,
) -> laravel::Result<()> {
    let (_tmp, library, expected) = scanned().await?;
    let root = PathBuf::from(&library.path);
    let before = contents(&root)?;
    let _queue = queue::fake();
    post_apply(&app, &library).await.assert_redirect_back_without_errors();
    let batch = only_batch(&library).await?;
    // No request can do this while the apply waits. The job still looks for itself.
    decide(&expected.groups[0].best, Decision::Reject).await?;

    app.job(ApplyBatch { batch: batch.clone() }).await.assert_succeeded();

    assert!(contents(&root)? == before);
    assert!(moved(&library).await?.is_empty());
    let batch = only_batch(&library).await?;
    assert_eq!(
        (batch.status, batch.error_kind),
        (BatchStatus::Partial, Some(BatchError::Cancelled))
    );
    assert!(!batch.is_undoable());
    assert_eq!(Library::find_or_fail(library.id).await?.status, LibraryStatus::Ready);

    Ok(())
}

#[laravel::test]
async fn forgetting_a_batch_does_not_bring_back_the_news_of_an_older_one(app: Application) -> laravel::Result<()> {
    let (tmp, library, expected) = scanned().await?;
    let group = &expected.groups[0];
    let held: Vec<&String> = group.members.iter().filter(|path| **path != group.best).collect();
    for path in &held {
        decide(path, Decision::Keep).await?;
    }
    post_apply(&app, &library).await.assert_redirect_back_without_errors();
    let first = only_batch(&library).await?;
    post_undo(&app, &first).await.assert_redirect_back_without_errors();
    post_apply(&app, &library).await.assert_redirect_back_without_errors();
    for path in &held {
        decide(path, Decision::Reject).await?;
    }
    post_apply(&app, &library).await.assert_redirect_back_without_errors();
    let batches = Batch::query().order_by(Batch::id).get().await?;
    assert_eq!(batches.len(), 3);
    let manifest = PathBuf::from(batches[2].manifest_path.clone().unwrap());
    fs::rename(manifest.parent().unwrap(), tmp.path().join("thrown-away"))?;

    post_forget(&app, &batches[2])
        .await
        .assert_redirect_back_without_errors();

    app.get("/")
        .await
        .assert_inertia()
        .equals("libraries.0.last_batch", Value::Null)
        .equals("libraries.0.undo_batch.id", batches[1].id);

    // What happens to an older batch from now on is news again.
    post_undo(&app, &batches[1]).await.assert_redirect_back_without_errors();
    app.get("/")
        .await
        .assert_inertia()
        .equals("libraries.0.last_batch.id", batches[1].id)
        .equals("libraries.0.last_batch.status", "undone");

    Ok(())
}

#[laravel::test]
async fn a_group_with_every_photo_rejected_keeps_them_all(app: Application) -> laravel::Result<()> {
    let (_tmp, library, expected) = scanned().await?;
    let root = PathBuf::from(&library.path);
    let burst = &expected.groups[0];
    reject(&burst.best).await?;

    app.get(review(&library))
        .await
        .assert_inertia()
        .equals("library.stats.groups_all_rejected", 1);

    post_apply(&app, &library).await.assert_redirect_back_without_errors();

    let batch = only_batch(&library).await?;
    assert_eq!(batch.status, BatchStatus::Applied);
    assert_eq!(batch.groups_skipped, 1);
    for member in &burst.members {
        assert!(root.join(member).is_file(), "{member} was taken");
    }
    let others: Vec<String> = expected_rejects(&expected)
        .into_iter()
        .filter(|path| !burst.members.contains(path))
        .collect();
    assert_eq!(moved(&library).await?, others);

    // Only that group is left.
    refused(
        post_apply(&app, &library).await,
        "apply",
        "Every group with rejects has no photo marked to keep. Keep at least one photo in a group.",
    );
    assert_eq!(Library::find_or_fail(library.id).await?.status, LibraryStatus::Ready);
    assert_eq!(Batch::query().count().await?, 1);

    Ok(())
}

#[laravel::test]
async fn photos_that_changed_stay_and_the_batch_can_still_be_undone(app: Application) -> laravel::Result<()> {
    let (_tmp, library, expected) = scanned().await?;
    let root = PathBuf::from(&library.path);
    let burst = &expected.groups[0];
    let changed = burst.members.iter().find(|path| **path != burst.best).unwrap();
    fs::write(root.join(changed), b"edited since the scan")?;
    // And the keeper of another group is gone: its group must not lose the rest.
    let other = &expected.groups[1];
    fs::remove_file(root.join(&other.best))?;
    let before = contents(&root)?;

    post_apply(&app, &library).await.assert_redirect_back_without_errors();

    let batch = only_batch(&library).await?;
    assert_eq!(batch.status, BatchStatus::Partial);
    assert_eq!(batch.error_kind, Some(BatchError::FilesFailed));
    assert_eq!(batch.groups_skipped, 1);
    let left = other.members.len() - 1;
    assert_eq!(batch.files_failed as usize, left + 1);
    assert_eq!(batch.problems.0.len(), left + 1);
    assert!(problem_paths(&batch.problems.0).contains(changed));
    assert_eq!(fs::read(root.join(changed))?, b"edited since the scan");
    for member in other.members.iter().filter(|path| **path != other.best) {
        assert!(root.join(member).is_file(), "{member} was taken");
    }
    let expected_moved: Vec<String> = expected_rejects(&expected)
        .into_iter()
        .filter(|path| path != changed && !other.members.contains(path))
        .collect();
    assert_eq!(moved(&library).await?, expected_moved);
    assert_eq!(batch.files_moved as usize, expected_moved.len());

    post_undo(&app, &batch).await.assert_redirect_back_without_errors();

    assert_eq!(only_batch(&library).await?.status, BatchStatus::Undone);
    let mut after = contents(&root)?;
    after.retain(|path, _| !path.starts_with(REVIEW_DIR));
    assert!(after == before);

    Ok(())
}

#[laravel::test]
async fn undo_refuses_when_something_is_in_the_way(app: Application) -> laravel::Result<()> {
    let (_tmp, mut library, expected) = scanned().await?;
    let root = PathBuf::from(&library.path);
    let before = contents(&root)?;
    let rejects = expected_rejects(&expected);
    post_apply(&app, &library).await.assert_redirect();
    let batch = only_batch(&library).await?;
    let taken = &rejects[0];
    fs::write(root.join(taken), b"another file")?;
    // A re-scan does not take the newcomer for the moved photo.
    start_scan(&mut library).await?;
    assert_eq!(moved(&library).await?, rejects);
    let applied = contents(&root)?;

    post_undo(&app, &batch).await.assert_redirect_back_without_errors();

    assert!(contents(&root)? == applied, "a refused undo moved something");
    let batch = only_batch(&library).await?;
    assert_eq!(batch.status, BatchStatus::Applied);
    assert_eq!(batch.error_kind, Some(BatchError::Conflicts));
    assert_eq!(
        batch.error.as_deref(),
        Some("Nothing was restored: 1 file is in the way. Move it aside, then undo again.")
    );
    assert_eq!(problem_paths(&batch.problems.0), std::slice::from_ref(taken));
    assert_eq!(moved(&library).await?, rejects);
    library.refresh().await?;
    assert_eq!(library.status, LibraryStatus::Ready);
    app.get(review(&library))
        .await
        .assert_inertia()
        .equals("library.undo_batch.error_kind", "conflicts")
        .equals("library.undo_batch.problems.0.path", taken.as_str());

    fs::remove_file(root.join(taken))?;
    post_undo(&app, &batch).await.assert_redirect_back_without_errors();

    let batch = only_batch(&library).await?;
    assert_eq!((batch.status, batch.error_kind), (BatchStatus::Undone, None));
    assert!(batch.problems.0.is_empty());
    let mut after = contents(&root)?;
    after.retain(|path, _| !path.starts_with(REVIEW_DIR));
    assert!(after == before);

    Ok(())
}

#[laravel::test]
async fn only_the_last_batch_can_be_undone(app: Application) -> laravel::Result<()> {
    let (_tmp, library, expected) = scanned().await?;
    let root = PathBuf::from(&library.path);
    let before = contents(&root)?;
    let later = &expected.groups[0];
    let held: Vec<&String> = later.members.iter().filter(|path| **path != later.best).collect();
    for path in &held {
        decide(path, Decision::Keep).await?;
    }
    post_apply(&app, &library).await.assert_redirect_back_without_errors();
    for path in &held {
        decide(path, Decision::Reject).await?;
    }
    post_apply(&app, &library).await.assert_redirect_back_without_errors();
    let batches = Batch::query().order_by(Batch::id).get().await?;
    assert_eq!(batches.len(), 2);

    refused(
        post_undo(&app, &batches[0]).await,
        "undo",
        "Only the last batch of a library can be undone. Undo the newer one first.",
    );
    assert_eq!(moved(&library).await?, expected_rejects(&expected));

    post_undo(&app, &batches[1]).await.assert_redirect_back_without_errors();
    assert_eq!(
        moved(&library).await?.len(),
        expected_rejects(&expected).len() - held.len()
    );
    post_undo(&app, &batches[0]).await.assert_redirect_back_without_errors();

    assert!(moved(&library).await?.is_empty());
    let mut after = contents(&root)?;
    after.retain(|path, _| !path.starts_with(REVIEW_DIR));
    assert!(after == before);

    Ok(())
}

#[laravel::test]
async fn an_apply_cut_short_is_read_back_from_its_manifest(app: Application) -> laravel::Result<()> {
    let (_tmp, library, expected) = scanned().await?;
    let root = PathBuf::from(&library.path);
    let before = contents(&root)?;
    let (batch, done) = cut_short(&library, &expected).await?;
    let half = contents(&root)?;

    // The queue takes the job up again.
    app.job(ApplyBatch { batch: batch.clone() })
        .attempt(2)
        .await
        .assert_succeeded();

    assert!(contents(&root)? == half, "a job taken up again moved something");
    let batch = Batch::find_or_fail(batch.id).await?;
    assert_eq!(batch.status, BatchStatus::Partial);
    assert_eq!(batch.error_kind, Some(BatchError::Interrupted));
    assert_eq!(batch.files_moved as usize, done.len());
    assert_eq!(moved(&library).await?, done);
    assert_eq!(Library::find_or_fail(library.id).await?.status, LibraryStatus::Ready);

    post_undo(&app, &batch).await.assert_redirect_back_without_errors();

    assert_eq!(only_batch(&library).await?.status, BatchStatus::Undone);
    let mut after = contents(&root)?;
    after.retain(|path, _| !path.starts_with(REVIEW_DIR));
    assert!(after == before);

    Ok(())
}

#[laravel::test]
async fn a_cut_short_apply_waits_for_a_library_that_is_away(app: Application) -> laravel::Result<()> {
    let (tmp, mut library, expected) = scanned().await?;
    let (batch, done) = cut_short(&library, &expected).await?;
    let aside = tmp.path().join("unplugged");
    fs::rename(&library.path, &aside)?;

    app.job(ApplyBatch { batch: batch.clone() })
        .attempt(2)
        .await
        .assert_succeeded();

    let batch = Batch::find_or_fail(batch.id).await?;
    assert_eq!(batch.status, BatchStatus::Applying);
    assert_eq!(batch.error_kind, Some(BatchError::LibraryNotFound));
    assert!(batch.is_undoable());
    // A scan must not take the photos it cannot account for as gone.
    library.refresh().await?;
    start_scan(&mut library).await?;
    assert_eq!(library.status, LibraryStatus::Error);
    assert_eq!(library.photos().count().await?, expected.files.len() as u64);

    fs::rename(&aside, &library.path)?;
    post_undo(&app, &batch).await.assert_redirect_back_without_errors();

    assert_eq!(only_batch(&library).await?.status, BatchStatus::Undone);
    assert!(done.iter().all(|path| Path::new(&library.path).join(path).is_file()));
    // What the last scan said about the library stays until the next one.
    library.refresh().await?;
    assert_eq!(library.status, LibraryStatus::Error);

    Ok(())
}

#[laravel::test]
async fn a_scan_after_a_lost_apply_does_not_forget_the_moved_photos(app: Application) -> laravel::Result<()> {
    let (_tmp, mut library, expected) = scanned().await?;
    let (batch, done) = cut_short(&library, &expected).await?;
    // Nothing has been heard of the job for long enough: the user scans.
    app.travel(1.hours());
    library.refresh().await?;

    assert!(start_scan(&mut library).await?);

    assert_eq!(library.status, LibraryStatus::Ready);
    assert_eq!(library.photos().count().await?, expected.files.len() as u64);
    assert_eq!(moved(&library).await?, done);
    let batch = Batch::find_or_fail(batch.id).await?;
    assert_eq!(batch.status, BatchStatus::Partial);
    app.get(review(&library))
        .await
        .assert_inertia()
        .equals("library.undo_batch.id", batch.id);

    Ok(())
}

#[laravel::test]
async fn a_queued_apply_is_dropped_if_the_library_was_taken_over(app: Application) -> laravel::Result<()> {
    let (_tmp, mut library, _) = scanned().await?;
    let root = PathBuf::from(&library.path);
    let before = contents(&root)?;
    let queue = queue::fake();
    post_apply(&app, &library).await.assert_redirect();
    let batch = only_batch(&library).await?;
    app.travel(1.hours());
    library.refresh().await?;
    assert!(start_scan(&mut library).await?);

    app.job(ApplyBatch { batch: batch.clone() }).await.assert_succeeded();

    assert!(contents(&root)? == before);
    let batch = Batch::find_or_fail(batch.id).await?;
    assert_eq!(batch.error_kind, Some(BatchError::Cancelled));
    assert!(!batch.is_undoable());
    assert_eq!(Library::find_or_fail(library.id).await?.status, LibraryStatus::Scanning);
    queue.assert_pushed_times::<ScanLibrary>(1);

    Ok(())
}

#[laravel::test]
async fn a_library_that_has_gone_is_reported_and_nothing_is_marked(app: Application) -> laravel::Result<()> {
    let (tmp, library, _) = scanned().await?;
    let aside = tmp.path().join("unplugged");
    fs::rename(&library.path, &aside)?;

    post_apply(&app, &library).await.assert_redirect_back_without_errors();

    let batch = only_batch(&library).await?;
    assert_eq!(batch.status, BatchStatus::Partial);
    assert_eq!(batch.error_kind, Some(BatchError::LibraryNotFound));
    assert_eq!((batch.files_moved, &batch.manifest_path), (0, &None));
    assert!(moved(&library).await?.is_empty());
    assert_eq!(Library::find_or_fail(library.id).await?.status, LibraryStatus::Ready);
    refused(
        post_undo(&app, &batch).await,
        "undo",
        "There is nothing to undo in this batch.",
    );

    // And one that goes between apply and undo stays undoable.
    fs::rename(&aside, &library.path)?;
    post_apply(&app, &library).await.assert_redirect_back_without_errors();
    let batch = Batch::query().order_by(Batch::id.desc()).first_or_fail().await?;
    fs::rename(&library.path, &aside)?;
    post_undo(&app, &batch).await.assert_redirect_back_without_errors();
    let batch = Batch::find_or_fail(batch.id).await?;
    assert_eq!(batch.error_kind, Some(BatchError::LibraryNotFound));
    assert!(batch.is_undoable());
    assert!(!moved(&library).await?.is_empty());

    fs::rename(&aside, &library.path)?;
    post_undo(&app, &batch).await.assert_redirect_back_without_errors();
    assert!(moved(&library).await?.is_empty());

    Ok(())
}

#[laravel::test]
async fn a_reject_deleted_from_the_review_folder_loses_its_row(app: Application) -> laravel::Result<()> {
    let (_tmp, library, expected) = scanned().await?;
    post_apply(&app, &library).await.assert_redirect();
    let batch = only_batch(&library).await?;
    let gone = &expected_rejects(&expected)[0];
    let folder = PathBuf::from(batch.manifest_path.clone().unwrap());
    fs::remove_file(folder.parent().unwrap().join(gone))?;

    post_undo(&app, &batch).await.assert_redirect_back_without_errors();

    assert_eq!(only_batch(&library).await?.status, BatchStatus::Undone);
    assert!(moved(&library).await?.is_empty());
    assert_eq!(library.photos().count().await?, expected.files.len() as u64 - 1);
    for group in library.groups().get().await? {
        assert_eq!(group.photos().count().await?, u64::from(group.size));
    }

    Ok(())
}

#[laravel::test]
async fn a_batch_whose_folder_the_user_threw_away_can_be_forgotten(app: Application) -> laravel::Result<()> {
    let (tmp, library, expected) = scanned().await?;
    let root = PathBuf::from(&library.path);
    post_apply(&app, &library).await.assert_redirect();
    let batch = only_batch(&library).await?;
    let folder = PathBuf::from(batch.manifest_path.clone().unwrap())
        .parent()
        .unwrap()
        .to_path_buf();
    offered(&app, false).await;
    refused(post_forget(&app, &batch).await, "forget", NOT_LOST);

    // Thrown away, and a new file takes the place of a photo that was in it.
    fs::rename(&folder, tmp.path().join("thrown-away"))?;
    let rejects = expected_rejects(&expected);
    let (replaced, gone) = (&rejects[0], &rejects[1]);
    fs::copy(root.join(&expected.groups[0].best), root.join(replaced))?;
    start_scan(&mut library.clone()).await?;
    assert_eq!(moved(&library).await?, rejects, "nothing is forgotten unasked");
    assert_eq!(only_batch(&library).await?.id, batch.id);
    offered(&app, true).await;
    let before = contents(&root)?;

    post_forget(&app, &batch).await.assert_redirect_back_without_errors();

    assert!(contents(&root)? == before, "forgetting touched a file");
    assert_eq!(library.batches().count().await?, 0);
    assert!(moved(&library).await?.is_empty());
    // The scan that follows has looked at the new file and dropped the rows of the others.
    let analysed = photo(replaced).await?;
    assert_eq!(analysed.size_bytes, fs::metadata(root.join(replaced))?.len());
    assert!(
        !Photo::query()
            .filter(Photo::rel_path.eq(gone.as_str()))
            .exists()
            .await?
    );
    assert_eq!(
        library.photos().count().await?,
        (expected.files.len() - rejects.len() + 1) as u64
    );
    assert_eq!(Library::find_or_fail(library.id).await?.status, LibraryStatus::Ready);

    Ok(())
}

#[laravel::test]
async fn a_batch_is_not_forgotten_unless_it_is_surely_gone(app: Application) -> laravel::Result<()> {
    let (tmp, library, _) = scanned().await?;
    let root = PathBuf::from(&library.path);
    post_apply(&app, &library).await.assert_redirect();
    let batch = only_batch(&library).await?;
    let marked = moved(&library).await?;
    let review = root.join(REVIEW_DIR);
    let kept = async || {
        offered(&app, false).await;
        refused(post_forget(&app, &batch).await, "forget", NOT_LOST);
    };

    // The drive is unplugged, with or without an empty folder left at its place.
    let aside = tmp.path().join("unplugged");
    fs::rename(&root, &aside)?;
    kept().await;
    fs::create_dir(&root)?;
    kept().await;
    fs::write(root.join("stray.txt"), b"another disk")?;
    kept().await;
    fs::remove_dir_all(&root)?;
    fs::rename(&aside, &root)?;

    // The review folder cannot be read, or is a link to somewhere that is away.
    fs::set_permissions(&review, fs::Permissions::from_mode(0o000))?;
    kept().await;
    fs::set_permissions(&review, fs::Permissions::from_mode(0o755))?;
    fs::rename(&review, tmp.path().join("review"))?;
    symlink(tmp.path().join("away"), &review)?;
    kept().await;

    assert_eq!(moved(&library).await?, marked);
    assert_eq!(only_batch(&library).await?.id, batch.id);

    Ok(())
}

#[laravel::test]
async fn only_the_last_batch_of_a_library_at_rest_is_forgotten(app: Application) -> laravel::Result<()> {
    let (tmp, library, expected) = scanned().await?;
    let held: Vec<&String> = expected.groups[0]
        .members
        .iter()
        .filter(|path| **path != expected.groups[0].best)
        .collect();
    for path in &held {
        decide(path, Decision::Keep).await?;
    }
    post_apply(&app, &library).await.assert_redirect();
    for path in &held {
        decide(path, Decision::Reject).await?;
    }
    post_apply(&app, &library).await.assert_redirect();
    let batches = Batch::query().order_by(Batch::id).get().await?;
    fs::rename(
        Path::new(&library.path).join(REVIEW_DIR),
        tmp.path().join("thrown-away"),
    )?;

    refused(
        post_forget(&app, &batches[0]).await,
        "forget",
        "Only the last batch of a library can be undone. Undo the newer one first.",
    );
    let lock = LibraryLock::try_acquire(library.id)?.unwrap();
    refused(post_forget(&app, &batches[1]).await, "forget", BUSY);
    drop(lock);
    app.delete(format!("/batches/{}", batches[1].id))
        .header("sec-fetch-site", "cross-site")
        .await
        .assert_status(419);
    app.delete("/batches/999999").await.assert_not_found();

    let queue = queue::fake();
    post_undo(&app, &batches[1]).await.assert_redirect();
    refused(post_forget(&app, &batches[1]).await, "forget", BUSY);
    app.job(UndoBatch {
        batch: batches[1].clone(),
    })
    .await
    .assert_succeeded();
    assert_eq!(Batch::query().count().await?, 2);

    post_forget(&app, &batches[1])
        .await
        .assert_redirect_back_without_errors();
    queue.assert_pushed_times::<ScanLibrary>(1);
    assert_eq!(Batch::query().count().await?, 1);
    assert_eq!(
        moved(&library).await?.len(),
        expected_rejects(&expected).len() - held.len()
    );

    Ok(())
}

#[laravel::test(app = app_with_a_queue)]
async fn an_apply_or_undo_that_waits_in_the_queue_is_not_taken_for_lost(app: Application) -> laravel::Result<()> {
    // Scanned by hand: nothing works the queue here.
    let (_tmp, mut library, _) = unscanned().await?;
    start_scan(&mut library).await?;
    let lock = LibraryLock::try_acquire(library.id)?.unwrap();
    scanning::scan(&mut library, lock).await?;
    db::table("jobs").delete().await?;

    post_apply(&app, &library).await.assert_redirect_back_without_errors();
    app.travel(3.hours());

    let status = format!("/libraries/{}/status", library.id);
    app.get(&status)
        .await
        .assert_json_path("status", "applying")
        .assert_json_path("stalled", false);
    library.refresh().await?;
    assert!(!start_scan(&mut library).await?, "the scan cancelled the apply");
    assert!(!start_regroup(&mut library).await?);
    let batch = only_batch(&library).await?;
    refused(
        post_undo(&app, &batch).await,
        "undo",
        "There is nothing to undo in this batch.",
    );

    // The same for an undo.
    app.job(ApplyBatch { batch: batch.clone() }).await.assert_succeeded();
    db::table("jobs").delete().await?;
    post_undo(&app, &batch).await.assert_redirect_back_without_errors();
    app.travel(3.hours());
    app.get(&status)
        .await
        .assert_json_path("status", "undoing")
        .assert_json_path("stalled", false);
    library.refresh().await?;
    assert!(!start_scan(&mut library).await?);
    refused(post_undo(&app, &batch).await, "undo", BUSY);

    // A job that is gone from the queue is lost.
    db::table("jobs").delete().await?;
    app.get(&status).await.assert_json_path("stalled", true);
    assert!(start_scan(&mut library).await?);

    Ok(())
}

fn app_with_a_queue() -> Application {
    app::testing::configure()
        .with_env("QUEUE_CONNECTION", "database")
        .create()
}

#[laravel::test]
async fn apply_and_undo_check_who_asks_and_what_for(app: Application) -> laravel::Result<()> {
    let queue = queue::fake();
    let library = Library::factory().create().await?;
    refused(
        post_apply(&app, &library).await,
        "apply",
        "Scan this library again before applying.",
    );
    let mut library = library;
    update!(library {
        status: LibraryStatus::Ready
    })
    .await?;
    refused(
        post_apply(&app, &library).await,
        "apply",
        "Nothing is marked to reject.",
    );
    assert_eq!(Library::find_or_fail(library.id).await?.status, LibraryStatus::Ready);

    app.post("/libraries/999999/apply").await.assert_not_found();
    app.post("/batches/999999/undo").await.assert_not_found();
    let batch = create!(Batch { library: &library }).await?;
    for url in [
        format!("/libraries/{}/apply", library.id),
        format!("/batches/{}/undo", batch.id),
    ] {
        app.post(url)
            .header("sec-fetch-site", "cross-site")
            .await
            .assert_status(419);
    }
    app.get(format!("/libraries/{}/apply", library.id))
        .await
        .assert_status(405);
    queue.assert_nothing_pushed();
    assert_eq!(Batch::query().count().await?, 1);

    Ok(())
}

/// Confirms the rejects as they are now, as a page that is up to date does.
async fn post_apply(app: &Application, library: &Library) -> TestResponse {
    let pending = PendingRejects::of(library.id).await.unwrap();
    confirm(app, library, &pending.fingerprint).await
}

/// Confirms the apply of a page that showed `fingerprint`.
async fn confirm(app: &Application, library: &Library, fingerprint: &str) -> TestResponse {
    app.post(format!("/libraries/{}/apply", library.id))
        .json(json!({ "rejects_fingerprint": fingerprint }))
        .from("/")
        .await
}

/// What a page shows of the pending rejects: how many, and what its apply is confirmed with.
async fn shown(app: &Application, url: &str, library: &str) -> (u64, String) {
    let (mut count, mut fingerprint) = (0, String::new());
    app.get(url)
        .await
        .assert_inertia()
        .satisfies(&format!("{library}.stats.rejects_pending"), |found: u64| {
            count = found;
            true
        })
        .satisfies(&format!("{library}.stats.rejects_fingerprint"), |found: String| {
            fingerprint = found;
            true
        });
    (count, fingerprint)
}

async fn decide_group(app: &Application, group: i64, action: &str) {
    app.post(format!("/groups/{group}/decision"))
        .json(json!({ "action": action }))
        .from("/")
        .await
        .assert_redirect_back_without_errors();
}

async fn post_forget(app: &Application, batch: &Batch) -> TestResponse {
    app.delete(format!("/batches/{}", batch.id))
        .header("accept", "application/json")
        .from("/")
        .await
}

async fn offered(app: &Application, expected: bool) {
    app.get("/")
        .await
        .assert_inertia()
        .equals("libraries.0.can_forget_batch", expected);
}

async fn post_undo(app: &Application, batch: &Batch) -> TestResponse {
    app.post(format!("/batches/{}/undo", batch.id))
        .header("accept", "application/json")
        .from("/")
        .await
}

fn refused(response: TestResponse, key: &str, message: &str) {
    response
        .assert_unprocessable()
        .assert_invalid_messages(&[(key, message)]);
}

async fn scanned() -> laravel::Result<(TempDir, Library, Expected)> {
    let (tmp, mut library, expected) = unscanned().await?;
    start_scan(&mut library).await?;
    Ok((tmp, library, expected))
}

async fn unscanned() -> laravel::Result<(TempDir, Library, Expected)> {
    let tmp = tempfile::tempdir()?;
    let root = tmp.path().join("set");
    let expected = fixtures::generate(&root)?;
    let library = create!(Library {
        kind: LibraryKind::Folder,
        path: fs::canonicalize(&root)?.to_string_lossy().into_owned(),
        name: "fixtures",
    })
    .await?;
    Ok((tmp, library, expected))
}

/// The state a process leaves that died after moving all but one reject, before saving anything.
async fn cut_short(library: &Library, expected: &Expected) -> laravel::Result<(Batch, Vec<String>)> {
    let mut batch = create!(Batch { library: library }).await?;
    let mut ready = library.clone();
    update!(ready {
        status: LibraryStatus::Applying
    })
    .await?;
    let mut done = expected_rejects(expected);
    let mut rejects = Vec::new();
    for path in &done {
        let analysis = photo(path).await?.analysis()?;
        rejects.push(Reject {
            rel_path: path.into(),
            stamp: analysis.stamp,
            content_hash: analysis.content_hash,
        });
    }
    let root = Path::new(&library.path);
    let report = apply::apply(root, &rejects)?;
    let manifest = report.manifest_path.unwrap();
    let last = done.pop().unwrap();
    fs::rename(manifest.parent().unwrap().join(&last), root.join(&last))?;
    update!(batch {
        manifest_path: manifest.to_string_lossy().into_owned()
    })
    .await?;
    Ok((batch, done))
}

fn expected_rejects(expected: &Expected) -> Vec<String> {
    let mut rejects: Vec<String> = expected
        .groups
        .iter()
        .flat_map(|group| group.members.iter().filter(|path| **path != group.best))
        .cloned()
        .collect();
    rejects.sort();
    rejects
}

async fn photo(rel_path: &str) -> laravel::Result<Photo> {
    Photo::query()
        .filter(Photo::rel_path.eq(rel_path))
        .first_or_fail()
        .await
}

async fn decide(rel_path: &str, decision: Decision) -> laravel::Result<()> {
    let mut photo = photo(rel_path).await?;
    update!(photo { decision: decision }).await?;
    Ok(())
}

async fn reject(rel_path: &str) -> laravel::Result<()> {
    decide(rel_path, Decision::Reject).await
}

async fn only_batch(library: &Library) -> laravel::Result<Batch> {
    assert_eq!(library.batches().count().await?, 1);
    library.batches().first_or_fail().await
}

/// Paths of the photos marked as moved, sorted.
async fn moved(library: &Library) -> laravel::Result<Vec<String>> {
    let photos = library
        .photos()
        .filter(Photo::moved_batch_id.is_not_null())
        .order_by(Photo::rel_path)
        .get()
        .await?;
    Ok(photos.into_iter().map(|photo| photo.rel_path).collect())
}

type Row = (i64, Option<i64>, Decision, Option<i64>);

async fn rows(library: &Library) -> laravel::Result<Vec<Row>> {
    let photos = library.photos().order_by(Photo::id).get().await?;
    assert!(Group::query().count().await? > 0);
    Ok(photos
        .iter()
        .map(|photo| (photo.id, photo.group_id, photo.decision, photo.moved_batch_id))
        .collect())
}

fn problem_paths(problems: &[Problem]) -> Vec<String> {
    problems.iter().map(|problem| problem.path.clone()).collect()
}

fn review(library: &Library) -> String {
    format!("/libraries/{}/review", library.id)
}

/// Every file below `root`, keyed by relative path.
fn contents(root: &Path) -> laravel::Result<BTreeMap<String, Vec<u8>>> {
    let mut found = BTreeMap::new();
    let mut folders = vec![root.to_path_buf()];
    while let Some(folder) = folders.pop() {
        for entry in fs::read_dir(folder)? {
            let path = entry?.path();
            if path.is_dir() {
                folders.push(path);
            } else {
                let name = path.strip_prefix(root)?.to_string_lossy().into_owned();
                found.insert(name, fs::read(path)?);
            }
        }
    }
    Ok(found)
}
