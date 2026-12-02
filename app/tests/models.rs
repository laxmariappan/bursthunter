use std::collections::HashMap;
use std::fs;
use std::path::Path;

use app::models::{
    Batch, BatchStatus, Decision, FileKind, Group, GroupKind, Library, LibraryKind, LibraryStatus, Photo, ScannedPhoto,
    TimeSource,
};
use bursthunter_engine::analyze::{Analysis, Options};
use bursthunter_engine::fixtures::{self, FakeLibrary};
use bursthunter_engine::group::{Candidate, Settings, group};
use bursthunter_engine::photos_albums::{AlbumId, AlbumKind, CreatedAlbum};
use bursthunter_engine::photos_source::AssetTable;
use bursthunter_engine::source::{ChangeStamp, Outcome, Scanned, Source, analyze_source};
use laravel::db;
use laravel::model::{create, update};
use laravel::testing::prelude::*;

#[laravel::test]
async fn new_rows_start_with_the_documented_defaults(_app: Application) -> laravel::Result<()> {
    let library = create!(Library {
        kind: LibraryKind::Folder,
        path: "/nonexistent/bursthunter/defaults",
        name: "defaults",
    })
    .await?;
    let photo = Photo::factory().for_(Photo::library, &library).create().await?;
    let batch = create!(Batch { library: &library }).await?;

    assert_eq!((library.burst_gap_secs, library.similar_threshold), (2, 10));
    assert_eq!(library.status, LibraryStatus::Idle);
    assert_eq!((library.progress_done, library.progress_total), (0, 0));
    assert_eq!(library.grouping_settings(), Settings::default());
    assert_eq!(photo.decision, Decision::None);
    assert_eq!(photo.file_kind, FileKind::Original);
    assert_eq!((photo.score, photo.group_id, photo.moved_batch_id), (None, None, None));
    assert_eq!(batch.status, BatchStatus::Applying);
    assert!(batch.albums.0.is_empty() && batch.undone_at.is_none());

    Ok(())
}

#[laravel::test]
async fn a_stored_folder_scan_can_be_compared_and_regrouped_without_the_files(
    _app: Application,
) -> laravel::Result<()> {
    let tmp = tempfile::tempdir()?;
    let root = tmp.path().join("set");
    let expected = fixtures::generate(&root)?;
    let source = Source::Folder { root: root.clone() };
    let scanned = analyze_source(&source, &HashMap::new(), &Options::default(), |_| {})?;
    let library = Library::factory().create().await?;

    store(&library, &scanned).await?;
    let photos = library.photos().order_by(Photo::source_key).get().await?;

    assert_eq!(photos.len(), expected.files.len());
    for (photo, result) in photos.iter().zip(&scanned.items) {
        assert_eq!(photo.change_stamp(), result.item.stamp);
        assert_eq!(&photo.analysis()?, analysis(&result.outcome));
    }

    let rescanned = analyze_source(&source, &stamps(&photos), &Options::default(), |_| {})?;
    assert!(rescanned.items.iter().all(|r| matches!(r.outcome, Outcome::Unchanged)));

    fs::remove_dir_all(&root)?;
    let stored = photos
        .iter()
        .map(Photo::analysis)
        .collect::<laravel::Result<Vec<_>>>()?;
    let candidates: Vec<Candidate> = photos
        .iter()
        .zip(&stored)
        .map(|(photo, analysis)| Candidate::new(Path::new(&photo.rel_path), analysis))
        .collect();
    assert_eq!(
        group(&candidates, &library.grouping_settings()).len(),
        expected.groups.len()
    );

    Ok(())
}

#[laravel::test]
async fn a_stored_photos_scan_keeps_the_asset_stamp(_app: Application) -> laravel::Result<()> {
    let tmp = tempfile::tempdir()?;
    let folder = tmp.path().join("set");
    fixtures::generate(&folder)?;
    let (fake, _) = FakeLibrary::from_fixtures(&tmp.path().join("photos"), AssetTable::Asset, &folder)?;
    let source = Source::Photos {
        library: fake.root().to_path_buf(),
        cache_dir: tmp.path().join("cache"),
    };
    let scanned = analyze_source(&source, &HashMap::new(), &Options::default(), |_| {})?;
    let library = Library::factory().apple_photos().create().await?;

    store(&library, &scanned).await?;
    let photos = library.photos().get().await?;

    assert!(!photos.is_empty());
    for photo in &photos {
        assert_eq!(photo.asset_uuid.as_ref(), Some(&photo.source_key));
        assert_eq!(photo.time_source, TimeSource::Asset);
        assert!(photo.asset_modified_at_ms.is_some());
    }
    let rescanned = analyze_source(&source, &stamps(&photos), &Options::default(), |_| {})?;
    assert!(rescanned.items.iter().all(|r| matches!(r.outcome, Outcome::Unchanged)));

    Ok(())
}

#[laravel::test]
async fn a_rescan_cannot_duplicate_a_library_or_a_photo(_app: Application) -> laravel::Result<()> {
    let library = Library::factory().create().await?;
    let other = Library::factory().create().await?;
    let photo = Photo::factory().for_(Photo::library, &library).create().await?;

    let same_path = Library::factory().create().path(&library.path).await;
    let same_key = Photo::factory()
        .for_(Photo::library, &library)
        .create()
        .source_key(&photo.source_key)
        .await;
    Photo::factory()
        .for_(Photo::library, &other)
        .create()
        .source_key(&photo.source_key)
        .await?;

    assert!(db::is_unique_violation(&same_path.unwrap_err()));
    assert!(db::is_unique_violation(&same_key.unwrap_err()));

    Ok(())
}

#[laravel::test]
async fn groups_and_batches_relate_to_their_photos(_app: Application) -> laravel::Result<()> {
    let library = Library::factory().create().await?;
    let (group, batch, photos) = grouped_and_moved(&library).await?;

    let group = Group::query()
        .with((Group::best_photo, Group::photos))
        .filter(Group::id.eq(group.id))
        .first_or_fail()
        .await?;

    assert_eq!(group.kind, GroupKind::Burst);
    assert_eq!(group.best_photo.as_ref().map(|photo| photo.id), Some(photos[0].id));
    assert_eq!(group.photos.len(), 2);
    assert_eq!(batch.photos().count().await?, 1);
    assert_eq!(library.groups().count().await?, 1);
    assert_eq!(library.batches().count().await?, 1);

    Ok(())
}

#[laravel::test]
async fn deleting_a_group_a_batch_or_a_best_photo_only_clears_references(app: Application) -> laravel::Result<()> {
    let library = Library::factory().create().await?;
    let (group, batch, mut photos) = grouped_and_moved(&library).await?;
    let (rejected, best) = (photos.remove(1), photos.remove(0));

    best.delete().await?;
    assert_eq!(Group::find_or_fail(group.id).await?.best_photo_id, None);

    group.delete().await?;
    batch.delete().await?;

    let rejected = Photo::find_or_fail(rejected.id).await?;
    assert_eq!((rejected.group_id, rejected.moved_batch_id), (None, None));
    app.assert_model_exists(&library).await;

    Ok(())
}

#[laravel::test]
async fn deleting_a_library_removes_its_rows_and_no_files(app: Application) -> laravel::Result<()> {
    let tmp = tempfile::tempdir()?;
    let photo_file = tmp.path().join("a.jpg");
    let manifest = tmp.path().join("manifest.json");
    fs::write(&photo_file, "not really a photo")?;
    fs::write(&manifest, "{}")?;
    let library = Library::factory()
        .create()
        .path(tmp.path().to_string_lossy().into_owned())
        .await?;
    let (_, mut batch, mut photos) = grouped_and_moved(&library).await?;
    update!(photos[0] { rel_path: "a.jpg" }).await?;
    update!(batch {
        manifest_path: manifest.to_string_lossy().into_owned()
    })
    .await?;
    let kept = Photo::factory().create().await?;

    library.delete().await?;

    app.assert_database_count("photos", 1).await;
    app.assert_database_empty("groups").await;
    app.assert_database_empty("batches").await;
    app.assert_model_exists(&kept).await;
    assert!(photo_file.exists() && manifest.exists());

    Ok(())
}

#[laravel::test]
async fn albums_are_recorded_on_the_batch_one_at_a_time(_app: Application) -> laravel::Result<()> {
    let mut batch = Batch::factory().create().await?;
    let albums = [
        album("A1/L0/040", AlbumKind::Review)?,
        album("B2/L0/040", AlbumKind::Best)?,
    ];

    for album in &albums {
        batch.record_album(album.clone()).await?;
        let stored = Batch::find_or_fail(batch.id).await?;
        assert_eq!(stored.albums.0.last(), Some(album));
    }

    assert_eq!(Batch::find_or_fail(batch.id).await?.albums.0, albums);

    Ok(())
}

#[laravel::test(app = app::testing::create_on_a_database_file)]
async fn sqlite_is_set_up_for_a_web_server_and_a_worker(_app: Application) -> laravel::Result<()> {
    let journal = db::query!("PRAGMA journal_mode").scalar::<String>().await?;
    let busy = db::query!("PRAGMA busy_timeout").scalar::<i64>().await?;
    let foreign_keys = db::query!("PRAGMA foreign_keys").scalar::<i64>().await?;

    assert_eq!(journal.as_deref(), Some("wal"));
    assert_eq!(busy, Some(15_000));
    assert_eq!(foreign_keys, Some(1));

    Ok(())
}

/// A group of two photos of which the second was rejected and moved.
async fn grouped_and_moved(library: &Library) -> laravel::Result<(Group, Batch, Vec<Photo>)> {
    let mut group = Group::factory().for_(Group::library, library).create().await?;
    let batch = Batch::factory().for_(Batch::library, library).create().await?;
    let mut photos = Photo::factory().for_(Photo::library, library).count(2).create().await?;
    update!(photos[0] { group_id: group.id, decision: Decision::Keep }).await?;
    update!(photos[1] { group_id: group.id, decision: Decision::Reject, moved_batch_id: batch.id }).await?;
    update!(group {
        best_photo_id: photos[0].id
    })
    .await?;

    Ok((group, batch, photos))
}

async fn store(library: &Library, scanned: &Scanned) -> laravel::Result<()> {
    for result in &scanned.items {
        let photo = ScannedPhoto::new(&result.item, analysis(&result.outcome))?;
        create!(Photo {
            library: library,
            ..photo
        })
        .await?;
    }

    Ok(())
}

fn analysis(outcome: &Outcome) -> &Analysis {
    match outcome {
        Outcome::Analyzed(analysis) => analysis,
        other => panic!("not analysed: {other:?}"),
    }
}

fn stamps(photos: &[Photo]) -> HashMap<String, ChangeStamp> {
    photos
        .iter()
        .map(|photo| (photo.source_key.clone(), photo.change_stamp()))
        .collect()
}

fn album(id: &str, kind: AlbumKind) -> laravel::Result<CreatedAlbum> {
    Ok(CreatedAlbum {
        id: AlbumId::try_from(id.to_owned())?,
        name: format!("BurstHunter \u{2013} {kind:?}"),
        kind,
    })
}
