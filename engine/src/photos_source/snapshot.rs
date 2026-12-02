//! A private, temporary copy of the library's database.
//!
//! Photos may be writing while we copy. Reading its files takes no lock (that would mean writing inside the
//! library), so instead the database and its `-wal` are checked for changes across the whole copy, and the copy
//! is repeated until they held still.

use std::fs;
use std::io::{self, ErrorKind};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::thread;
use std::time::{Duration, SystemTime};

use super::{DATABASE, PhotosError, library_error};
use crate::time::unix_nanos;

const ATTEMPTS: u32 = 5;
const PAUSE: Duration = Duration::from_millis(200);
/// Appended to the database's name, in the order they are copied. SQLite rebuilds the `-shm` of the copy.
const SUFFIXES: [&str; 3] = ["", "-wal", "-shm"];
/// The files whose change means the copy is no good. `-shm` also changes when Photos only reads.
const WATCHED: usize = 2;
const COPY_NAME: &str = "Photos.sqlite";

/// A directory this value created, removed with everything in it when dropped.
pub(super) struct Snapshot {
    dir: PathBuf,
    database: PathBuf,
}

impl Snapshot {
    pub(super) fn database(&self) -> &Path {
        &self.database
    }

    fn create(cache: &Path) -> Result<Self, PhotosError> {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let name = format!(
            "photos-db-{}-{}-{}",
            std::process::id(),
            unix_nanos(SystemTime::now()),
            NEXT.fetch_add(1, Ordering::Relaxed)
        );
        let dir = cache.join(name);
        let mut builder = fs::DirBuilder::new();
        #[cfg(unix)]
        std::os::unix::fs::DirBuilderExt::mode(&mut builder, 0o700);
        builder.create(&dir).map_err(|source| PhotosError::Io {
            path: dir.clone(),
            source,
        })?;
        let database = dir.join(COPY_NAME);
        Ok(Self { dir, database })
    }
}

impl Drop for Snapshot {
    fn drop(&mut self) {
        // Best effort: there is nobody to tell.
        let _ = fs::remove_dir_all(&self.dir);
    }
}

pub(super) fn take(library: &Path, cache: &Path) -> Result<Snapshot, PhotosError> {
    let snapshot = Snapshot::create(cache)?;
    copy_still(library, &snapshot.database, PAUSE, &mut |from, to| {
        fs::copy(from, to).map(|_| ())
    })?;
    Ok(snapshot)
}

type Copier<'a> = dyn FnMut(&Path, &Path) -> io::Result<()> + 'a;

fn copy_still(library: &Path, to: &Path, pause: Duration, copy: &mut Copier<'_>) -> Result<(), PhotosError> {
    let from = library.join(DATABASE);
    let sources = SUFFIXES.map(|suffix| with_suffix(&from, suffix));
    let targets = SUFFIXES.map(|suffix| with_suffix(to, suffix));
    let look = || -> Result<[Option<Stamp>; WATCHED], PhotosError> {
        let of = |path: &Path| stamp(path).map_err(|e| library_error(library, path, e));
        Ok([of(&sources[0])?, of(&sources[1])?])
    };

    for attempt in 0..ATTEMPTS {
        thread::sleep(pause * attempt);
        for target in &targets {
            match fs::remove_file(target) {
                Err(source) if source.kind() != ErrorKind::NotFound => {
                    return Err(PhotosError::Io {
                        path: target.clone(),
                        source,
                    });
                }
                _ => {}
            }
        }
        let before = look()?;
        if before[0].is_none() {
            return Err(PhotosError::NoDatabase(library.to_path_buf()));
        }
        for (source, target) in sources.iter().zip(&targets) {
            // A FIFO or a folder here is not something to copy.
            match stamp(source).map_err(|e| library_error(library, source, e))? {
                Some(_) => {}
                None => continue,
            }
            match copy(source, target) {
                Ok(()) => make_private(target)?,
                // Gone since we looked: the comparison below sees it.
                Err(error) if error.kind() == ErrorKind::NotFound => {}
                Err(error) => return Err(library_error(library, source, error)),
            }
        }
        if look()? == before {
            return Ok(());
        }
    }
    Err(PhotosError::Busy)
}

#[derive(Debug, PartialEq, Eq)]
struct Stamp {
    size: u64,
    mtime_ns: i64,
}

/// `None` if there is no such file.
fn stamp(path: &Path) -> io::Result<Option<Stamp>> {
    match fs::metadata(path) {
        Ok(meta) if meta.is_file() => Ok(Some(Stamp {
            size: meta.len(),
            mtime_ns: unix_nanos(meta.modified()?),
        })),
        Ok(_) => Err(io::Error::other("not a regular file")),
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error),
    }
}

fn with_suffix(path: &Path, suffix: &str) -> PathBuf {
    let mut name = path.as_os_str().to_owned();
    name.push(suffix);
    PathBuf::from(name)
}

/// A copy takes over the permissions of its source; SQLite needs to write the `-shm`, and nobody else needs any.
fn make_private(path: &Path) -> Result<(), PhotosError> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(path, fs::Permissions::from_mode(0o600)).map_err(|source| PhotosError::Io {
            path: path.to_path_buf(),
            source,
        })?;
    }
    #[cfg(not(unix))]
    let _ = path;
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::io::Write;

    use super::*;

    fn library() -> (tempfile::TempDir, PathBuf) {
        let tmp = tempfile::tempdir().unwrap();
        fs::create_dir(tmp.path().join("database")).unwrap();
        fs::write(tmp.path().join(DATABASE), b"database").unwrap();
        fs::write(with_suffix(&tmp.path().join(DATABASE), "-wal"), b"wal").unwrap();
        let target = tmp.path().join("copy");
        (tmp, target)
    }

    fn append(path: &Path) {
        let mut file = fs::OpenOptions::new().append(true).open(path).unwrap();
        file.write_all(b"+more").unwrap();
    }

    #[test]
    fn a_database_written_during_the_copy_is_copied_again() {
        let (tmp, target) = library();
        let wal = with_suffix(&tmp.path().join(DATABASE), "-wal");
        let mut copies = 0;
        copy_still(tmp.path(), &target, Duration::ZERO, &mut |from, to| {
            fs::copy(from, to)?;
            copies += 1;
            if copies == 2 {
                append(&wal);
            }
            Ok(())
        })
        .unwrap();
        assert_eq!(copies, 4);
        assert_eq!(fs::read(with_suffix(&target, "-wal")).unwrap(), b"wal+more");
    }

    #[test]
    fn a_wal_that_disappears_is_not_left_in_the_copy() {
        let (tmp, target) = library();
        let wal = with_suffix(&tmp.path().join(DATABASE), "-wal");
        copy_still(tmp.path(), &target, Duration::ZERO, &mut |from, to| {
            fs::copy(from, to)?;
            if from.ends_with("Photos.sqlite-wal") {
                fs::remove_file(&wal)?;
            }
            Ok(())
        })
        .unwrap();
        assert!(!with_suffix(&target, "-wal").exists());
    }

    #[test]
    fn a_database_that_never_holds_still_is_busy() {
        let (tmp, target) = library();
        let database = tmp.path().join(DATABASE);
        let result = copy_still(tmp.path(), &target, Duration::ZERO, &mut |from, to| {
            fs::copy(from, to)?;
            append(&database);
            Ok(())
        });
        assert!(matches!(result, Err(PhotosError::Busy)));
    }

    #[test]
    fn a_refused_copy_is_a_permission_error() {
        let (tmp, target) = library();
        // What macOS answers without Full Disk Access: "Operation not permitted".
        let result = copy_still(tmp.path(), &target, Duration::ZERO, &mut |_, _| {
            Err(io::Error::from(rustix::io::Errno::PERM))
        });
        assert!(matches!(result, Err(PhotosError::PermissionDenied { .. })));
    }
}
