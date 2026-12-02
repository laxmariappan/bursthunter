//! Adding a library (PRD F1 and P1). A path is looked at, never written to.

use std::fs::{self, File, Metadata};
use std::io::{self, ErrorKind};
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};

use bursthunter_engine::photos_source::DATABASE;
use bursthunter_engine::scan::{REVIEW_DIR, leads_into_photos_library};
use laravel::model::create;
use laravel::task;

use crate::actions::scanning;
use crate::config::data::DataDir;
use crate::models::{Library, LibraryKind};

/// Why a path cannot be added. The message is for the user.
#[derive(Debug, thiserror::Error)]
pub enum Refusal {
    #[error("Type the full path, starting with /.")]
    NotAbsolute,
    #[error("There is nothing at this path. Check the spelling, or connect the drive it is on.")]
    NotFound,
    /// For Apple Photos this is PRD P4.
    #[error("{}", scanning::permission_denied_message(*.0))]
    PermissionDenied(LibraryKind),
    #[error("This is not a folder.")]
    NotAFolder,
    #[error("This path has characters that BurstHunter cannot store. Rename the folder, then add it.")]
    NotUtf8,
    #[error("This folder is part of a Photos library. Add it as an Apple Photos library instead.")]
    InPhotosLibrary,
    #[error("This is not a Photos library. Choose the item whose name ends in .photoslibrary.")]
    NotAPhotosLibrary,
    #[error("BurstHunter keeps its own data inside this folder. Add a more specific folder.")]
    HoldsData,
    #[error("This folder is inside BurstHunter's own data. Choose a folder of your photos.")]
    InsideData,
    #[error("This is a folder of photos BurstHunter set aside for review. Add the folder of your photos instead.")]
    ReviewFolder,
    #[error("This library has been added already.")]
    AlreadyAdded,
    #[error("This path cannot be read. The BurstHunter log has the details.")]
    Unreadable,
}

/// Stores the library under its canonical path.
pub async fn add(kind: LibraryKind, path: &str) -> laravel::Result<Result<Library, Refusal>> {
    let data = laravel::config().section::<DataDir>().root().to_path_buf();
    let existing: Vec<String> = Library::all().await?.into_iter().map(|library| library.path).collect();
    let input = PathBuf::from(path);
    let checked = task::spawn_blocking(move || check(kind, &input, &data, &existing)).await?;
    let (path, name) = match checked {
        Ok(checked) => checked,
        Err(refusal) => return Ok(Err(refusal)),
    };
    let library = create!(Library {
        kind: kind,
        path: path,
        name: name
    })
    .await?;
    Ok(Ok(library))
}

/// Blocks. Returns the canonical path and a name for the library.
fn check(kind: LibraryKind, input: &Path, data: &Path, existing: &[String]) -> Result<(String, String), Refusal> {
    if !input.is_absolute() {
        return Err(Refusal::NotAbsolute);
    }
    let failed = |error: io::Error| refusal(kind, &error);
    let path = fs::canonicalize(input).map_err(failed)?;
    let metadata = fs::metadata(&path).map_err(failed)?;
    if !metadata.is_dir() {
        return Err(Refusal::NotAFolder);
    }
    let text = path.to_str().ok_or(Refusal::NotUtf8)?.to_owned();

    let data = fs::canonicalize(data).map_err(failed)?;
    if is_within(&data, &metadata) {
        return Err(Refusal::HoldsData);
    }
    if is_within(&path, &fs::metadata(&data).map_err(failed)?) {
        return Err(Refusal::InsideData);
    }

    if path.iter().any(|part| part.eq_ignore_ascii_case(REVIEW_DIR)) {
        return Err(Refusal::ReviewFolder);
    }

    match kind {
        LibraryKind::Folder => {
            if leads_into_photos_library(&path).map_err(failed)? {
                return Err(Refusal::InPhotosLibrary);
            }
            fs::read_dir(&path)
                .map_err(failed)?
                .next()
                .transpose()
                .map_err(failed)?;
        }
        LibraryKind::ApplePhotos => check_photos_library(&path)?,
    }

    // By file identity too: on a case-insensitive disk one folder has many spellings.
    let added = existing
        .iter()
        .any(|other| *other == text || fs::metadata(other).is_ok_and(|other| is_same(&other, &metadata)));
    if added {
        return Err(Refusal::AlreadyAdded);
    }

    let name = match kind {
        LibraryKind::Folder => path.file_name(),
        LibraryKind::ApplePhotos => path.file_stem(),
    };
    let name = name.and_then(|name| name.to_str()).unwrap_or(&text).to_owned();
    Ok((text, name))
}

/// Blocks. Whether `path` is a Photos library whose database can be opened.
pub(crate) fn check_photos_library(path: &Path) -> Result<(), Refusal> {
    let named = path
        .extension()
        .is_some_and(|extension| extension.eq_ignore_ascii_case("photoslibrary"));
    if !named {
        return Err(Refusal::NotAPhotosLibrary);
    }
    let failed = |error: io::Error| match error.kind() {
        ErrorKind::NotFound | ErrorKind::NotADirectory => Refusal::NotAPhotosLibrary,
        _ => refusal(LibraryKind::ApplePhotos, &error),
    };
    let database = path.join(DATABASE);
    // Asked first: opening something that is not a file could block.
    if !fs::metadata(&database).map_err(failed)?.is_file() {
        return Err(Refusal::NotAPhotosLibrary);
    }
    File::open(&database).map_err(failed)?;
    Ok(())
}

fn refusal(kind: LibraryKind, error: &io::Error) -> Refusal {
    match error.kind() {
        ErrorKind::NotFound => Refusal::NotFound,
        ErrorKind::NotADirectory => Refusal::NotAFolder,
        ErrorKind::PermissionDenied => Refusal::PermissionDenied(kind),
        _ => {
            tracing::warn!(%error, "cannot add a library");
            Refusal::Unreadable
        }
    }
}

/// Whether `dir` is `path` or one of the folders above it.
fn is_within(path: &Path, dir: &Metadata) -> bool {
    path.ancestors()
        .any(|ancestor| fs::metadata(ancestor).is_ok_and(|ancestor| is_same(&ancestor, dir)))
}

fn is_same(a: &Metadata, b: &Metadata) -> bool {
    (a.dev(), a.ino()) == (b.dev(), b.ino())
}
