//! Where the generator may write. It never touches a Photos library, `~/Pictures` or anyone else's files.

use std::fs;
use std::io::{ErrorKind, Write};
use std::path::{Component, Path, PathBuf};

use super::FixtureError;

const MARKER_FILE: &str = ".bursthunter-fixtures";
const MARKER: &[u8] = b"bursthunter fixtures v1\n";

/// A directory this generator owns.
pub(super) struct Destination {
    root: PathBuf,
}

impl Destination {
    pub(super) fn claim(out: &Path) -> Result<Self, FixtureError> {
        let home = std::env::var_os("HOME").map(PathBuf::from);
        let root = check(out, home.as_deref())?;
        let marker = root.join(MARKER_FILE);
        match fs::symlink_metadata(&root) {
            Ok(meta) if meta.is_dir() => {
                let ours = fs::read(&marker).is_ok_and(|content| content == MARKER);
                if !ours && fs::read_dir(&root).map_err(io(&root))?.next().is_some() {
                    return Err(FixtureError::NotOurDirectory(root));
                }
            }
            Ok(_) => return Err(FixtureError::NotOurDirectory(root)),
            Err(error) if error.kind() == ErrorKind::NotFound => fs::create_dir_all(&root).map_err(io(&root))?,
            Err(error) => return Err(io(&root)(error)),
        }
        let destination = Self { root };
        destination.write(MARKER_FILE, MARKER)?;
        Ok(destination)
    }

    /// Creates `rel_path` with `bytes`. An existing file is left alone if identical, otherwise it is an error.
    pub(super) fn write(&self, rel_path: &str, bytes: &[u8]) -> Result<PathBuf, FixtureError> {
        let mut path = self.root.clone();
        let mut parts = rel_path.split('/').peekable();
        while let Some(part) = parts.next() {
            path.push(part);
            if parts.peek().is_none() {
                break;
            }
            match fs::symlink_metadata(&path) {
                Ok(meta) if meta.is_dir() => {}
                Ok(_) => return Err(FixtureError::WouldOverwrite(path)),
                Err(error) if error.kind() == ErrorKind::NotFound => fs::create_dir(&path).map_err(io(&path))?,
                Err(error) => return Err(io(&path)(error)),
            }
        }
        match fs::OpenOptions::new().write(true).create_new(true).open(&path) {
            Ok(mut file) => file.write_all(bytes).map_err(io(&path))?,
            Err(error) if error.kind() == ErrorKind::AlreadyExists => {
                let regular = fs::symlink_metadata(&path).map_err(io(&path))?.is_file();
                if !regular || fs::read(&path).map_err(io(&path))? != bytes {
                    return Err(FixtureError::WouldOverwrite(path));
                }
            }
            Err(error) => return Err(io(&path)(error)),
        }
        Ok(path)
    }
}

pub(super) fn io(path: &Path) -> impl FnOnce(std::io::Error) -> FixtureError {
    let path = path.to_path_buf();
    move |source| FixtureError::Io { path, source }
}

/// The physical location of `out`, or an error if nothing may be written there.
fn check(out: &Path, home: Option<&Path>) -> Result<PathBuf, FixtureError> {
    let resolved = resolve(out)?;
    let forbidden = |reason| FixtureError::ForbiddenDestination {
        path: resolved.clone(),
        reason,
    };
    if lowercase_parts(&resolved)
        .iter()
        .any(|part| part.ends_with(".photoslibrary"))
    {
        return Err(forbidden("it is inside a Photos library"));
    }
    let Some(home) = home else {
        return Err(forbidden("HOME is not set, so ~/Pictures cannot be ruled out"));
    };
    let pictures = resolve(&home.join("Pictures"))?;
    // Compared without case: the default macOS file system ignores it.
    if lowercase_parts(&resolved).starts_with(&lowercase_parts(&pictures)) {
        return Err(forbidden("it is inside ~/Pictures"));
    }
    Ok(resolved)
}

/// Makes `path` absolute and follows symlinks and `..` in the part that already exists.
fn resolve(path: &Path) -> Result<PathBuf, FixtureError> {
    let absolute = std::path::absolute(path).map_err(io(path))?;
    let mut resolved = PathBuf::new();
    for component in absolute.components() {
        match component {
            Component::CurDir => {}
            Component::ParentDir => {
                resolved.pop();
            }
            other => {
                resolved.push(other);
                match fs::symlink_metadata(&resolved) {
                    Ok(_) => resolved = fs::canonicalize(&resolved).map_err(io(&resolved))?,
                    Err(error) if error.kind() == ErrorKind::NotFound => {}
                    Err(error) => return Err(io(&resolved)(error)),
                }
            }
        }
    }
    Ok(resolved)
}

fn lowercase_parts(path: &Path) -> Vec<String> {
    path.components()
        .map(|part| part.as_os_str().to_string_lossy().to_lowercase())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fake_home() -> tempfile::TempDir {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../.bursthunter-data/fixtures");
        fs::create_dir_all(&root).unwrap();
        let home = tempfile::Builder::new().prefix("test-home-").tempdir_in(root).unwrap();
        fs::create_dir(home.path().join("Pictures")).unwrap();
        home
    }

    fn is_forbidden(path: &Path, home: Option<&Path>) -> bool {
        matches!(check(path, home), Err(FixtureError::ForbiddenDestination { .. }))
    }

    #[test]
    fn pictures_is_off_limits_however_it_is_spelled() {
        let home = fake_home();
        let h = home.path();
        for path in [
            "Pictures",
            "Pictures/new/deeper",
            "pictures/x",
            "elsewhere/../Pictures/x",
        ] {
            assert!(is_forbidden(&h.join(path), Some(h)), "{path}");
        }
        assert!(!is_forbidden(&h.join("Pictures-not/x"), Some(h)));
        assert!(is_forbidden(&h.join("anywhere"), None));
    }

    #[cfg(unix)]
    #[test]
    fn a_symlink_does_not_sneak_into_pictures_or_a_library() {
        let home = fake_home();
        let h = home.path();
        fs::create_dir(h.join("Some.photoslibrary")).unwrap();
        std::os::unix::fs::symlink(h.join("Pictures"), h.join("to-pictures")).unwrap();
        std::os::unix::fs::symlink(h.join("Some.photoslibrary"), h.join("to-library")).unwrap();
        assert!(is_forbidden(&h.join("to-pictures/x"), Some(h)));
        assert!(is_forbidden(&h.join("to-library/x"), Some(h)));

        std::os::unix::fs::symlink(h.join("missing"), h.join("dangling")).unwrap();
        assert!(check(&h.join("dangling/x"), Some(h)).is_err());
    }
}
