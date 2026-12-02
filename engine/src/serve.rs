//! Opens photos to show them (PRD F11, F12). What is stored about where a photo is gets no trust: a file is
//! reached from a folder one name at a time, no symlink is followed, and everything is checked on the open file,
//! so that nothing swapped in afterwards can change what is read.

use std::ffi::OsStr;
use std::fs::{self, File};
use std::io::{self, ErrorKind, Read, Seek};
use std::path::{Component, Path};

use rustix::fs::{CWD, Mode, OFlags};

use crate::convert;
use crate::photos_source::{DERIVATIVES, ORIGINALS};
use crate::scan::{REVIEW_DIR, is_photos_library, photo_kind};
use crate::thumbs;

const FOLDER: OFlags = OFlags::RDONLY.union(OFlags::DIRECTORY).union(OFlags::CLOEXEC);

/// Which paths of a library hold photos that may be shown.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LibraryLayout {
    /// Anything a scan would list: not hidden, not in a review folder or a Photos library.
    Folder,
    /// Only [`ORIGINALS`] and [`DERIVATIVES`].
    Photos,
}

/// What a photo file holds, going by its content.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Format {
    Jpeg,
    Png,
    Webp,
    /// Browsers cannot show it: serve the JPEG copy in the thumbnail cache.
    Heic,
}

/// An opened photo, positioned at its start.
#[derive(Debug)]
pub struct Opened {
    pub file: File,
    pub format: Format,
}

/// Opens the photo at `rel_path` of the library at `library`, which must be canonical. It must have the name and
/// the content of a photo.
pub fn photo(layout: LibraryLayout, library: &Path, rel_path: &Path) -> io::Result<Opened> {
    let allowed = match layout {
        LibraryLayout::Folder => is_listed(rel_path),
        LibraryLayout::Photos => rel_path.starts_with(ORIGINALS) || rel_path.starts_with(DERIVATIVES),
    };
    if !allowed || photo_kind(rel_path).is_none() {
        return Err(refused("not a place for a photo"));
    }
    let mut file = open_beneath(library, rel_path)?;
    let mut start = Vec::with_capacity(12);
    (&mut file).take(12).read_to_end(&mut start)?;
    file.rewind()?;
    let format = format(&start).ok_or_else(|| refused("not a photo"))?;
    Ok(Opened { file, format })
}

/// Opens a whole JPEG at `rel_path` below `root`, which must be canonical: a cached thumbnail or copy.
pub fn jpeg(root: &Path, rel_path: &Path) -> io::Result<File> {
    let mut file = open_beneath(root, rel_path)?;
    if !thumbs::has_jpeg_ends(&mut file)? {
        return Err(refused("not a whole JPEG"));
    }
    Ok(file)
}

/// A regular file below `root`, reached without following any link.
fn open_beneath(root: &Path, rel_path: &Path) -> io::Result<File> {
    // A root that has become a link, or sits below one, is not the folder that was registered.
    if fs::canonicalize(root)? != root {
        return Err(refused("the folder has moved"));
    }
    let names = rel_path
        .components()
        .map(|component| match component {
            Component::Normal(name) => Ok(name),
            _ => Err(refused("not a plain relative path")),
        })
        .collect::<io::Result<Vec<&OsStr>>>()?;
    let (name, folders) = names.split_last().ok_or_else(|| refused("an empty path"))?;
    let mut folder = rustix::fs::openat(CWD, root, FOLDER | OFlags::NOFOLLOW, Mode::empty())?;
    for name in folders {
        folder = rustix::fs::openat(&folder, *name, FOLDER | OFlags::NOFOLLOW, Mode::empty())?;
    }
    // Non-blocking, so that a named pipe cannot hang the caller.
    let flags = OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::CLOEXEC;
    let file = File::from(rustix::fs::openat(&folder, *name, flags, Mode::empty())?);
    if !file.metadata()?.is_file() {
        return Err(refused("not a regular file"));
    }
    Ok(file)
}

/// Whether a folder scan would go to `rel_path`.
fn is_listed(rel_path: &Path) -> bool {
    let mut parts = rel_path.components().peekable();
    while let Some(part) = parts.next() {
        let Component::Normal(name) = part else { return false };
        let is_folder = parts.peek().is_some();
        if name.as_encoded_bytes().starts_with(b".")
            || (is_folder && (name.eq_ignore_ascii_case(REVIEW_DIR) || is_photos_library(name)))
        {
            return false;
        }
    }
    true
}

fn format(start: &[u8]) -> Option<Format> {
    if start.starts_with(&[0xFF, 0xD8, 0xFF]) {
        Some(Format::Jpeg)
    } else if start.starts_with(b"\x89PNG\r\n\x1a\n") {
        Some(Format::Png)
    } else if start.starts_with(b"RIFF") && start.get(8..12) == Some(b"WEBP") {
        Some(Format::Webp)
    } else {
        convert::is_heif(start).then_some(Format::Heic)
    }
}

fn refused(reason: &'static str) -> io::Error {
    io::Error::new(ErrorKind::PermissionDenied, reason)
}
