//! QA probes for milestones M3 and M4, on generated fixtures in temporary folders.

use std::fs;
use std::path::Path;

use app::actions::batches::PendingRejects;
use app::actions::scanning::start_scan;
use app::models::{Batch, BatchStatus, Decision, Library, LibraryKind, Photo};
use bursthunter_engine::fixtures::{self, Expected};
use bursthunter_engine::scan::REVIEW_DIR;
use laravel::model::{create, update};
use laravel::testing::prelude::*;
use serde_json::json;
use tempfile::TempDir;

#[laravel::test]
async fn an_older_batch_can_be_undone_after_the_newest_review_folder_is_thrown_away(
    app: Application,
) -> laravel::Result<()> {
    let (tmp, library, expected) = scanned().await?;
    let group = &expected.groups[0];
    let held: Vec<&String> = group.members.iter().filter(|path| **path != group.best).collect();
    for path in &held {
        decide(path, Decision::Keep).await?;
    }
    apply(&app, &library).await;
    for path in &held {
        decide(path, Decision::Reject).await?;
    }
    apply(&app, &library).await;
    let batches = Batch::query().order_by(Batch::id).get().await?;
    assert_eq!(batches.len(), 2);

    // The user reclaims the space of the newest batch. Moved aside, within the temporary folder.
    let manifest = batches[1].manifest_path.clone().unwrap();
    fs::rename(Path::new(&manifest).parent().unwrap(), tmp.path().join("thrown-away"))?;

    undo(&app, &batches[1]).await;
    // Only the user can give the lost batch up.
    forget(&app, &batches[1]).await;
    undo(&app, &batches[0]).await;

    assert_eq!(Batch::find_or_fail(batches[0].id).await?.status, BatchStatus::Undone);
    Ok(())
}

#[laravel::test]
async fn a_review_folder_is_not_added_as_a_library(app: Application) -> laravel::Result<()> {
    let tmp = tempfile::tempdir()?;
    let folder = tmp.path().join(REVIEW_DIR).join("20260101-000000");
    fs::create_dir_all(&folder)?;

    app.post("/libraries")
        .header("sec-fetch-site", "same-origin")
        .json(json!({ "kind": "folder", "path": folder }))
        .await;

    assert_eq!(Library::query().count().await?, 0);
    Ok(())
}

async fn apply(app: &Application, library: &Library) {
    let pending = PendingRejects::of(library.id).await.unwrap();
    app.post(format!("/libraries/{}/apply", library.id))
        .header("sec-fetch-site", "same-origin")
        .json(json!({ "rejects_fingerprint": pending.fingerprint }))
        .await
        .assert_redirect();
}

async fn undo(app: &Application, batch: &Batch) {
    app.post(format!("/batches/{}/undo", batch.id))
        .header("sec-fetch-site", "same-origin")
        .await
        .assert_redirect();
}

async fn forget(app: &Application, batch: &Batch) {
    app.delete(format!("/batches/{}", batch.id))
        .header("sec-fetch-site", "same-origin")
        .await
        .assert_redirect();
}

async fn scanned() -> laravel::Result<(TempDir, Library, Expected)> {
    let tmp = tempfile::tempdir()?;
    let root = tmp.path().join("set");
    let expected = fixtures::generate(&root)?;
    let mut library = create!(Library {
        kind: LibraryKind::Folder,
        path: fs::canonicalize(&root)?.to_string_lossy().into_owned(),
        name: "fixtures",
    })
    .await?;
    start_scan(&mut library).await?;
    Ok((tmp, library, expected))
}

async fn decide(rel_path: &str, decision: Decision) -> laravel::Result<()> {
    let mut photo = Photo::query()
        .filter(Photo::rel_path.eq(rel_path))
        .first_or_fail()
        .await?;
    update!(photo { decision: decision }).await?;
    Ok(())
}
