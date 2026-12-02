//! Image serving (PRD F11, F12). Every tampered row here is something only a damaged or hostile database could
//! hold, and none of it may reach a file.

use std::fs;
use std::os::unix::fs::symlink;
use std::path::{Path, PathBuf};

use app::actions::scanning::start_scan;
use app::config::data::DataDir;
use app::models::{Batch, Library, LibraryKind, Photo};
use bursthunter_engine::convert::Sips;
use bursthunter_engine::fixtures::{self, FakeLibrary};
use bursthunter_engine::photos_source::AssetTable;
use laravel::model::{create, update};
use laravel::testing::TestResponse;
use laravel::testing::prelude::*;
use tempfile::TempDir;

#[laravel::test]
async fn a_photo_and_its_thumbnail_are_served_privately(app: Application) -> laravel::Result<()> {
    let scanned = scanned().await?;
    let photo = &scanned.photo;
    let original = fs::read(scanned.root.join(&photo.rel_path))?;

    let full = app.get(full_url(photo)).await;
    shows(&full, "image/jpeg", &original);
    let thumb = app.get(thumb_url(photo)).await;
    shows(&thumb, "image/jpeg", &fs::read(cached(photo, "jpg"))?);
    for response in [&full, &thumb] {
        response.assert_header_missing("set-cookie");
    }

    let version = thumb.header("etag").unwrap().to_owned();
    app.get(thumb_url(photo))
        .header("if-none-match", &version)
        .await
        .assert_status(304)
        .assert_header("x-content-type-options", "nosniff");
    app.get(full_url(photo))
        .header("host", "evil.example")
        .await
        .assert_status(400);

    Ok(())
}

#[laravel::test]
async fn the_content_type_follows_the_content(app: Application) -> laravel::Result<()> {
    let mut scanned = scanned().await?;

    for (name, start, content_type) in [
        ("a.png", &b"\x89PNG\r\n\x1a\nrest"[..], "image/png"),
        ("a.webp", b"RIFF\x04\0\0\0WEBPrest", "image/webp"),
        ("really-a-png.JPG", b"\x89PNG\r\n\x1a\nrest", "image/png"),
    ] {
        fs::write(scanned.root.join(name), start)?;
        point(&mut scanned.photo, name).await?;
        shows(&app.get(full_url(&scanned.photo)).await, content_type, start);
    }

    Ok(())
}

#[laravel::test]
async fn a_tampered_path_reaches_nothing(app: Application) -> laravel::Result<()> {
    let mut scanned = scanned().await?;
    let root = scanned.root.clone();
    let outside = scanned.tmp.path().join("outside");
    fs::create_dir(&outside)?;
    let outside = fs::canonicalize(outside)?;
    let jpeg = fs::read(root.join(&scanned.photo.rel_path))?;
    fs::write(outside.join("secret.jpg"), &jpeg)?;
    let other = other_library(scanned.tmp.path()).await?;
    fs::write(Path::new(&other.path).join("theirs.jpg"), &jpeg)?;
    symlink(outside.join("secret.jpg"), root.join("link.jpg"))?;
    symlink(&outside, root.join("linked"))?;
    symlink(root.join(&scanned.photo.rel_path), root.join("inner.jpg"))?;
    for folder in [
        "sub",
        ".hidden",
        "_bursthunter_review",
        "Old.photoslibrary",
        "folder.jpg",
    ] {
        fs::create_dir(root.join(folder))?;
    }
    for name in [
        ".hidden/a.jpg",
        "_bursthunter_review/a.jpg",
        "Old.photoslibrary/a.jpg",
        "a.txt",
    ] {
        fs::write(root.join(name), &jpeg)?;
    }
    fs::write(root.join("words.jpg"), "not a picture")?;
    // No thumbnail to fall back on, so each request has to go to the path.
    fs::remove_file(cached(&scanned.photo, "jpg"))?;

    let absolute_outside = outside.join("secret.jpg");
    let absolute_inside = root.join(&scanned.photo.rel_path);
    for path in [
        "../outside/secret.jpg",
        "sub/../../outside/secret.jpg",
        "../other/theirs.jpg",
        "..%2Foutside%2Fsecret.jpg",
        absolute_outside.to_str().unwrap(),
        absolute_inside.to_str().unwrap(),
        "link.jpg",
        "linked/secret.jpg",
        "inner.jpg",
        ".hidden/a.jpg",
        "_bursthunter_review/a.jpg",
        "Old.photoslibrary/a.jpg",
        "a.txt",
        "words.jpg",
        "folder.jpg",
        "missing.jpg",
        "",
    ] {
        point(&mut scanned.photo, path).await?;
        for url in [full_url(&scanned.photo), thumb_url(&scanned.photo)] {
            app.get(&url).await.assert_not_found();
        }
    }
    assert!(!cached(&scanned.photo, "jpg").exists());

    Ok(())
}

#[laravel::test]
async fn a_library_folder_swapped_for_a_link_is_not_followed(app: Application) -> laravel::Result<()> {
    let scanned = scanned().await?;
    let elsewhere = scanned.tmp.path().join("elsewhere");
    fs::rename(&scanned.root, &elsewhere)?;
    symlink(&elsewhere, &scanned.root)?;
    fs::remove_file(cached(&scanned.photo, "jpg"))?;

    app.get(full_url(&scanned.photo)).await.assert_not_found();
    app.get(thumb_url(&scanned.photo)).await.assert_not_found();

    Ok(())
}

#[laravel::test]
async fn encoded_traversal_in_a_url_reaches_nothing(app: Application) -> laravel::Result<()> {
    let scanned = scanned().await?;
    let id = scanned.photo.id;

    for url in [
        "/photos/..%2F..%2FCargo.toml/thumb".to_owned(),
        "/photos/%2e%2e%2f%2e%2e%2fCargo.toml/full".to_owned(),
        format!("/photos/{id}%2F..%2F..%2FCargo.toml/full"),
        format!("/photos/{id}/full/..%2F..%2FCargo.toml"),
        format!("/photos/{id}/full/../../../Cargo.toml"),
        format!("/photos/{id}/..%2Fthumb"),
        format!("/photos/{id}/thumb%00.jpg"),
        "/photos/../Cargo.toml".to_owned(),
        "/..%2FCargo.toml".to_owned(),
        "/photos".to_owned(),
        format!("/photos/{id}"),
        "/photos/999999/thumb".to_owned(),
        "/photos/999999/full".to_owned(),
    ] {
        app.get(&url).await.assert_not_found();
    }

    Ok(())
}

#[laravel::test]
async fn a_missing_thumbnail_is_made_again_in_the_cache_only(app: Application) -> laravel::Result<()> {
    let scanned = scanned().await?;
    let thumb = cached(&scanned.photo, "jpg");
    let made = fs::read(&thumb)?;
    let before = names(&scanned.root)?;

    fs::remove_file(&thumb)?;
    shows(&app.get(thumb_url(&scanned.photo)).await, "image/jpeg", &made);
    assert_eq!(fs::read(&thumb)?, made);

    // A link in its place is replaced, and what it led to is neither sent nor written.
    let secret = scanned.tmp.path().join("secret");
    fs::write(&secret, "secret")?;
    fs::remove_file(&thumb)?;
    symlink(&secret, &thumb)?;
    shows(&app.get(thumb_url(&scanned.photo)).await, "image/jpeg", &made);
    assert_eq!(fs::read(&secret)?, b"secret");
    assert_eq!(names(&scanned.root)?, before);

    // Another picture at that path is not the photo.
    fs::remove_file(&thumb)?;
    let mut changed = fs::read(scanned.root.join(&scanned.photo.rel_path))?;
    changed.push(0);
    fs::write(scanned.root.join(&scanned.photo.rel_path), changed)?;
    app.get(thumb_url(&scanned.photo)).await.assert_not_found();
    assert!(!thumb.exists());

    Ok(())
}

#[laravel::test]
async fn a_tampered_hash_or_a_linked_cache_folder_reaches_nothing(app: Application) -> laravel::Result<()> {
    let mut scanned = scanned().await?;
    let thumb = cached(&scanned.photo, "jpg");
    let folder = thumb.parent().unwrap().to_path_buf();
    let moved = scanned.tmp.path().join("cache");
    fs::rename(&folder, &moved)?;
    symlink(&moved, &folder)?;
    app.get(thumb_url(&scanned.photo)).await.assert_not_found();

    fs::copy(
        scanned.root.join(&scanned.photo.rel_path),
        scanned.tmp.path().join("x.jpg"),
    )?;
    let hash = format!("{}/x", scanned.tmp.path().display());
    update!(scanned.photo { content_hash: hash }).await?;
    app.get(thumb_url(&scanned.photo)).await.assert_not_found();

    Ok(())
}

#[laravel::test]
async fn a_moved_photo_keeps_its_thumbnail_but_has_no_file(app: Application) -> laravel::Result<()> {
    let mut scanned = scanned().await?;
    let batch = create!(Batch {
        library: &scanned.library
    })
    .await?;
    update!(scanned.photo {
        moved_batch_id: batch.id
    })
    .await?;

    // Even if something else is at its old place by now.
    app.get(full_url(&scanned.photo)).await.assert_not_found();
    app.get(thumb_url(&scanned.photo)).await.assert_ok();
    fs::remove_file(cached(&scanned.photo, "jpg"))?;
    app.get(thumb_url(&scanned.photo)).await.assert_not_found();

    Ok(())
}

#[laravel::test]
async fn a_photos_library_shows_only_originals_and_renditions(app: Application) -> laravel::Result<()> {
    let tmp = tempfile::tempdir()?;
    let set = tmp.path().join("set");
    fixtures::generate(&set)?;
    let (fake, _) = FakeLibrary::from_fixtures(&tmp.path().join("photos"), AssetTable::Asset, &set)?;
    let (library, mut photo) = scan(LibraryKind::ApplePhotos, fake.root()).await?;
    let root = PathBuf::from(&library.path);
    let original = fs::read(root.join(&photo.rel_path))?;
    assert!(photo.rel_path.starts_with("originals/"));

    shows(&app.get(full_url(&photo)).await, "image/jpeg", &original);
    app.get(thumb_url(&photo)).await.assert_ok();

    fs::create_dir_all(root.join("resources/derivatives/A"))?;
    fs::write(root.join("resources/derivatives/A/a.jpeg"), "x")?;
    fs::write(root.join("resources/derivatives/A/a.jpg"), &original)?;
    point(&mut photo, "resources/derivatives/A/a.jpg").await?;
    shows(&app.get(full_url(&photo)).await, "image/jpeg", &original);

    for folder in ["database", "resources"] {
        fs::write(root.join(folder).join("a.jpg"), &original)?;
    }
    fs::write(tmp.path().join("secret.jpg"), &original)?;
    symlink(tmp.path().join("secret.jpg"), root.join("originals/secret.jpg"))?;
    for path in [
        "database/a.jpg",
        "resources/a.jpg",
        "originals/../database/a.jpg",
        "originals/../../secret.jpg",
        "originals/secret.jpg",
        "database/Photos.sqlite",
    ] {
        point(&mut photo, path).await?;
        app.get(full_url(&photo)).await.assert_not_found();
    }

    Ok(())
}

#[laravel::test]
async fn a_heic_photo_is_shown_as_its_jpeg_copy(app: Application) -> laravel::Result<()> {
    // Only macOS has the converter.
    if Sips::find().is_none() {
        return Ok(());
    }
    let tmp = tempfile::tempdir()?;
    let set = tmp.path().join("set");
    let expected = fixtures::generate(&set)?;
    let folder = tmp.path().join("heic");
    fs::create_dir(&folder)?;
    let converted = std::process::Command::new("/usr/bin/sips")
        .args(["-s", "format", "heic"])
        .arg(set.join(&expected.singles[0]))
        .arg("--out")
        .arg(folder.join("a.heic"))
        .output()?;
    assert!(converted.status.success());
    let (_, photo) = scan(LibraryKind::Folder, &folder).await?;
    let copy = cached(&photo, "converted.jpg");

    shows(&app.get(full_url(&photo)).await, "image/jpeg", &fs::read(&copy)?);

    fs::remove_file(&copy)?;
    fs::remove_file(cached(&photo, "jpg"))?;
    app.get(full_url(&photo))
        .await
        .assert_ok()
        .assert_header("content-type", "image/jpeg");
    app.get(thumb_url(&photo)).await.assert_ok();
    assert!(copy.is_file());
    assert_eq!(names(&folder)?, ["a.heic"]);
    let cache = names(copy.parent().unwrap())?;
    assert!(cache.iter().all(|name| !name.starts_with(".tmp-")), "{cache:?}");

    Ok(())
}

struct Scanned {
    tmp: TempDir,
    /// Canonical.
    root: PathBuf,
    library: Library,
    photo: Photo,
}

async fn scanned() -> laravel::Result<Scanned> {
    let tmp = tempfile::tempdir()?;
    let set = tmp.path().join("set");
    fixtures::generate(&set)?;
    let (library, photo) = scan(LibraryKind::Folder, &set).await?;
    Ok(Scanned {
        root: PathBuf::from(&library.path),
        tmp,
        library,
        photo,
    })
}

/// The library at `root`, and its first photo.
async fn scan(kind: LibraryKind, root: &Path) -> laravel::Result<(Library, Photo)> {
    let path = fs::canonicalize(root)?.to_string_lossy().into_owned();
    let mut library = create!(Library {
        kind: kind,
        path: path,
        name: "fixtures"
    })
    .await?;
    start_scan(&mut library).await?;
    let photo = library.photos().order_by(Photo::id).first_or_fail().await?;
    Ok((library, photo))
}

async fn other_library(tmp: &Path) -> laravel::Result<Library> {
    let root = tmp.join("other");
    fs::create_dir(&root)?;
    create!(Library {
        kind: LibraryKind::Folder,
        path: fs::canonicalize(root)?.to_string_lossy().into_owned(),
        name: "other"
    })
    .await
}

async fn point(photo: &mut Photo, rel_path: &str) -> laravel::Result<()> {
    let rel_path = rel_path.to_owned();
    update!(photo { rel_path: rel_path }).await?;
    Ok(())
}

#[track_caller]
fn shows(response: &TestResponse, content_type: &str, bytes: &[u8]) {
    response
        .assert_ok()
        .assert_header("content-type", content_type)
        .assert_header("x-content-type-options", "nosniff")
        .assert_header("cache-control", "private, no-cache")
        .assert_header("cross-origin-resource-policy", "same-origin");
    assert_eq!(response.text(), String::from_utf8_lossy(bytes));
}

fn thumb_url(photo: &Photo) -> String {
    format!("/photos/{}/thumb", photo.id)
}

fn full_url(photo: &Photo) -> String {
    format!("/photos/{}/full", photo.id)
}

fn cached(photo: &Photo, extension: &str) -> PathBuf {
    laravel::config()
        .section::<DataDir>()
        .thumbs(photo.library_id)
        .join(format!("{}.{extension}", photo.content_hash))
}

fn names(folder: &Path) -> laravel::Result<Vec<String>> {
    let mut names = fs::read_dir(folder)?
        .map(|entry| Ok(entry?.file_name().to_string_lossy().into_owned()))
        .collect::<laravel::Result<Vec<_>>>()?;
    names.sort();
    Ok(names)
}
