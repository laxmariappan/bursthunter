use std::ffi::OsString;
use std::fs;
use std::os::unix::fs::{PermissionsExt, symlink};
use std::path::Path;

use app::config::data::{Build, DataDir, DataDirError, OVERRIDE, Platform};
use app::release;
use laravel::config::Env;
use laravel::config::app::Environment;
use laravel::crypt::Cipher;
use laravel::testing::MakesConsoleRequests;
use laravel::testing::prelude::*;

fn resolve<const N: usize>(variables: [(&str, &str); N], build: Build, platform: Platform) -> DataDir {
    DataDir::resolve(&Env::from_iter(variables), build, platform)
}

fn chosen(dir: &Path) -> DataDir {
    DataDir::from_env(&Env::from_iter([(OVERRIDE, text(dir))]))
}

fn text(path: &Path) -> &str {
    path.to_str().unwrap()
}

fn mode(path: &Path) -> u32 {
    fs::metadata(path).unwrap().permissions().mode() & 0o777
}

#[laravel::test]
fn debug_builds_keep_data_in_the_repository() {
    let data = resolve(
        [("APP_BASE_PATH", "/repo/app"), ("HOME", "/home/u")],
        Build::Debug,
        Platform::MacOs,
    );

    assert_eq!(data.root(), Path::new("/repo/app/../.bursthunter-data"));
}

#[laravel::test]
fn release_builds_use_the_platforms_application_data_directory() {
    let release = |variables: [(&str, &str); 2], platform| resolve(variables, Build::Release, platform);

    assert_eq!(
        release([("HOME", "/home/u"), ("XDG_DATA_HOME", "/xdg")], Platform::MacOs).root(),
        Path::new("/home/u/Library/Application Support/BurstHunter")
    );
    assert_eq!(
        release([("HOME", "/home/u"), ("XDG_DATA_HOME", "/xdg")], Platform::Xdg).root(),
        Path::new("/xdg/bursthunter")
    );
    // The XDG specification says to ignore a relative value.
    assert_eq!(
        release([("HOME", "/home/u"), ("XDG_DATA_HOME", "xdg")], Platform::Xdg).root(),
        Path::new("/home/u/.local/share/bursthunter")
    );
}

#[laravel::test]
fn the_environment_variable_overrides_both_builds() {
    for build in [Build::Debug, Build::Release] {
        let data = resolve([(OVERRIDE, "/elsewhere"), ("HOME", "/home/u")], build, Platform::MacOs);

        assert_eq!(data.root(), Path::new("/elsewhere"));
    }
}

#[laravel::test]
fn without_a_home_directory_the_variable_is_required() {
    let env = Env::from_iter([("APP_BASE_PATH", "/repo/app")]);

    let data = DataDir::resolve(&env, Build::Release, Platform::Xdg);

    assert!(env.validate().unwrap_err().to_string().contains(OVERRIDE));
    assert!(matches!(data.prepare(), Err(DataDirError::Unset)));
}

#[laravel::test]
fn every_file_has_its_place_in_the_data_directory() {
    let data = chosen(Path::new("/data"));

    assert_eq!(data.database(), Path::new("/data/bursthunter.sqlite"));
    assert_eq!(data.thumbs(7), Path::new("/data/thumbs/7"));
    assert_eq!(data.photos_db_cache(), Path::new("/data/photos-db"));
    assert_eq!(data.app_key_file(), Path::new("/data/app.key"));
}

#[laravel::test]
fn directories_are_for_their_owner_only() -> laravel::Result<()> {
    let tmp = tempfile::tempdir()?;
    let data = chosen(&tmp.path().join("nested/data"));

    data.prepare()?;

    for dir in [
        data.root().to_path_buf(),
        data.photos_db_cache(),
        tmp.path().join("nested/data/thumbs"),
    ] {
        assert_eq!(mode(&dir), 0o700, "{}", dir.display());
    }

    fs::set_permissions(data.root(), fs::Permissions::from_mode(0o755))?;
    data.prepare()?;

    assert_eq!(mode(data.root()), 0o700);

    Ok(())
}

#[laravel::test]
fn someone_elses_folder_is_left_alone() -> laravel::Result<()> {
    let tmp = tempfile::tempdir()?;
    let folder = tmp.path().join("documents");
    fs::create_dir(&folder)?;
    fs::write(folder.join("letter.txt"), "hello")?;
    fs::set_permissions(&folder, fs::Permissions::from_mode(0o755))?;

    assert!(matches!(chosen(&folder).prepare(), Err(DataDirError::NotOurs(_))));

    assert_eq!(mode(&folder), 0o755);
    assert_eq!(fs::read_dir(&folder)?.count(), 1);

    Ok(())
}

#[laravel::test]
fn nothing_is_created_inside_a_photos_library() -> laravel::Result<()> {
    let tmp = tempfile::tempdir()?;
    let library = tmp.path().join("Fake.photoslibrary");
    fs::create_dir(&library)?;
    symlink(&library, tmp.path().join("link"))?;

    for dir in [library.join("data"), tmp.path().join("link/data"), library.clone()] {
        assert!(matches!(chosen(&dir).prepare(), Err(DataDirError::InPhotosLibrary(_))));
    }

    assert_eq!(fs::read_dir(&library)?.count(), 0);

    Ok(())
}

#[laravel::test]
fn the_application_key_is_made_once_and_kept_private() -> laravel::Result<()> {
    let tmp = tempfile::tempdir()?;
    let data = chosen(&tmp.path().join("data"));
    data.prepare()?;

    let key = data.app_key(Cipher::Aes256Cbc)?;

    assert!(key.starts_with("base64:"));
    assert_eq!(data.app_key(Cipher::Aes256Cbc)?, key);
    assert_eq!(fs::read_to_string(data.app_key_file())?, key);
    assert_eq!(mode(&data.app_key_file()), 0o600);

    Ok(())
}

#[laravel::test]
async fn tests_never_use_the_real_data_directory(app: Application) {
    let data = app.config().section::<DataDir>().clone();

    assert!(data.root().starts_with(env!("CARGO_MANIFEST_DIR")));
    assert!(data.root().to_string_lossy().contains("storage/app/.bursthunter-data/"));
    assert!(data.photos_db_cache().is_dir());
}

#[laravel::test]
async fn starting_removes_abandoned_copies_of_the_photos_database() -> laravel::Result<()> {
    let tmp = tempfile::tempdir()?;
    let data = chosen(&tmp.path().join("data"));
    data.prepare()?;
    let abandoned = data.photos_db_cache().join("photos-db-1-2-3");
    fs::create_dir(&abandoned)?;
    fs::write(abandoned.join("Photos.sqlite"), "copy")?;
    let app = app::testing::configure().with_env(OVERRIDE, text(data.root())).create();

    app.boot().await?;

    assert!(!abandoned.exists());

    Ok(())
}

#[laravel::test]
async fn a_release_build_sets_itself_up_on_a_fresh_machine() -> laravel::Result<()> {
    let tmp = tempfile::tempdir()?;
    let root = tmp.path().join("Application Support/BurstHunter");
    let variables = [(OVERRIDE, text(&root)), ("APP_BASE_PATH", env!("CARGO_MANIFEST_DIR"))]
        .map(|(name, value)| (name.to_owned(), value.to_owned()));
    let app = app::configure().replace_env(release::environment(variables)).create();

    app.command("migrate --force").await.assert_successful();

    let config = app.config();
    assert_eq!(config.app.env, Environment::Production);
    assert!(!config.app.debug);
    assert_eq!(config.app.key, Some(fs::read_to_string(root.join("app.key"))?));
    assert!(root.join("bursthunter.sqlite").is_file());
    assert_eq!(mode(&root), 0o700);

    Ok(())
}

#[laravel::test]
fn only_the_server_and_the_worker_migrate_first() {
    let needs = |line: &str| release::needs_migration(&line.split_whitespace().map(OsString::from).collect::<Vec<_>>());

    for line in [
        "",
        "serve",
        "serve --port=9000",
        "--port 9000",
        "-v --port=9000",
        "--no-ansi",
        "queue:work --stop-when-empty",
    ] {
        assert!(needs(line), "{line}");
    }
    for line in ["migrate --force", "route:list", "--help", "serve -h", "--version"] {
        assert!(!needs(line), "{line}");
    }
}
