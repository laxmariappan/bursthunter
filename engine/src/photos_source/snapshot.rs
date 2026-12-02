//! A private, temporary copy of the library's database.
//!
//! Photos may be writing while we copy. Reading its files takes no lock (that would mean writing inside the
//! library), so instead the database and its `-wal` are checked for changes across the whole copy, and the copy
//! is repeated until they held still.
//!
//! A process that is killed cannot remove its copy, so the next one does. Each copy's folder holds a file that
//! its owner keeps locked; the system drops the lock when the owner dies. The cache folder itself is locked
//! while folders are made or swept, so none is seen half made.

use std::ffi::OsStr;
use std::fs::{self, File};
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
const PREFIX: &str = "photos-db-";
/// Locked by the process that is using the folder.
const OWNER: &str = "owner.lock";
/// Everything we or SQLite put into a folder. Nothing else is ever removed from one.
const CONTENTS: [&str; 5] = [
    COPY_NAME,
    "Photos.sqlite-wal",
    "Photos.sqlite-shm",
    "Photos.sqlite-journal",
    OWNER,
];

/// A directory this value created, removed with the copy in it when dropped.
pub(super) struct Snapshot {
    dir: PathBuf,
    database: PathBuf,
    _owner: File,
}

impl Snapshot {
    pub(super) fn database(&self) -> &Path {
        &self.database
    }

    /// The caller holds the lock on `cache`.
    fn create(cache: &Path) -> Result<Self, PhotosError> {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let name = format!(
            "{PREFIX}{}-{}-{}",
            std::process::id(),
            unix_nanos(SystemTime::now()),
            NEXT.fetch_add(1, Ordering::Relaxed)
        );
        let dir = cache.join(name);
        let mut builder = fs::DirBuilder::new();
        #[cfg(unix)]
        std::os::unix::fs::DirBuilderExt::mode(&mut builder, 0o700);
        builder.create(&dir).map_err(cache_error(&dir))?;
        let owner = File::create_new(dir.join(OWNER))
            .and_then(|file| file.try_lock().map(|()| file).map_err(io::Error::from))
            .map_err(cache_error(&dir));
        match owner {
            Ok(owner) => Ok(Self {
                database: dir.join(COPY_NAME),
                dir,
                _owner: owner,
            }),
            Err(error) => {
                discard(&dir);
                Err(error)
            }
        }
    }
}

impl Drop for Snapshot {
    fn drop(&mut self) {
        // Best effort: there is nobody to tell, and the next sweep tries again.
        discard(&self.dir);
    }
}

pub(super) fn take(library: &Path, cache: &Path) -> Result<Snapshot, PhotosError> {
    let snapshot = {
        let _cache = lock(cache)?;
        // Leftovers that cannot be removed are no reason not to read the library.
        let _ = sweep_locked(cache);
        Snapshot::create(cache)?
    };
    copy_still(library, &snapshot.database, PAUSE, &mut |from, to| {
        fs::copy(from, to).map(|_| ())
    })?;
    Ok(snapshot)
}

/// Removes the folders that dead processes left in `cache`, and says how many.
pub(super) fn sweep(cache: &Path) -> Result<usize, PhotosError> {
    let _cache = lock(cache)?;
    sweep_locked(cache).map_err(cache_error(cache))
}

fn cache_error(path: &Path) -> impl FnOnce(io::Error) -> PhotosError {
    let path = path.to_path_buf();
    move |source| PhotosError::Io { path, source }
}

/// Waits for the lock on the cache folder, which is held as long as the returned handle.
fn lock(cache: &Path) -> Result<File, PhotosError> {
    File::open(cache)
        .and_then(|folder| folder.lock().map(|()| folder))
        .map_err(cache_error(cache))
}

fn sweep_locked(cache: &Path) -> io::Result<usize> {
    let mut removed = 0;
    for entry in fs::read_dir(cache)? {
        let entry = entry?;
        // The type of a link is not that of what it points to, so links are never entered.
        if is_snapshot_name(&entry.file_name())
            && entry.file_type()?.is_dir()
            && abandoned(&entry.path())
            && discard(&entry.path())
        {
            removed += 1;
        }
    }
    Ok(removed)
}

fn is_snapshot_name(name: &OsStr) -> bool {
    name.to_str()
        .and_then(|name| name.strip_prefix(PREFIX))
        .is_some_and(|rest| !rest.is_empty() && rest.bytes().all(|byte| byte.is_ascii_digit() || byte == b'-'))
}

/// Whether no living process owns the folder. In doubt, it does.
fn abandoned(dir: &Path) -> bool {
    let owner = dir.join(OWNER);
    match fs::symlink_metadata(&owner) {
        Ok(meta) if meta.is_file() => File::open(owner).is_ok_and(|file| file.try_lock().is_ok()),
        Ok(_) => false,
        Err(error) => error.kind() == ErrorKind::NotFound,
    }
}

/// Removes the files of a snapshot and then its folder, which stays if anything else is in it. Not recursive.
fn discard(dir: &Path) -> bool {
    for name in CONTENTS {
        // A link is removed itself, never its target. Failures show when the folder is removed.
        let _ = fs::remove_file(dir.join(name));
    }
    fs::remove_dir(dir).is_ok()
}

type Copier<'a> = dyn FnMut(&Path, &Path) -> io::Result<()> + 'a;

/// `library` must be canonical.
fn copy_still(library: &Path, to: &Path, pause: Duration, copy: &mut Copier<'_>) -> Result<(), PhotosError> {
    let from = library.join(DATABASE);
    let sources = SUFFIXES.map(|suffix| with_suffix(&from, suffix));
    let targets = SUFFIXES.map(|suffix| with_suffix(to, suffix));
    // The file to read and its stamp, if there is one.
    let find = |path: &Path| -> Result<Option<(PathBuf, Stamp)>, PhotosError> {
        let failed = |error| library_error(library, path, error);
        let real = match fs::canonicalize(path) {
            Ok(real) => real,
            Err(error) if error.kind() == ErrorKind::NotFound => return Ok(None),
            Err(error) => return Err(failed(error)),
        };
        if !real.starts_with(library) {
            return Err(PhotosError::OutsideLibrary(path.to_path_buf()));
        }
        Ok(stamp(&real).map_err(failed)?.map(|stamp| (real, stamp)))
    };
    let look = || -> Result<[Option<Stamp>; WATCHED], PhotosError> {
        let of = |path: &Path| Ok::<_, PhotosError>(find(path)?.map(|(_, stamp)| stamp));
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
            let Some((real, _)) = find(source)? else { continue };
            match copy(&real, target) {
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

    struct Library {
        _tmp: tempfile::TempDir,
        root: PathBuf,
    }

    impl Library {
        fn path(&self) -> &Path {
            &self.root
        }
    }

    fn library() -> (Library, PathBuf) {
        let tmp = tempfile::tempdir().unwrap();
        let root = fs::canonicalize(tmp.path()).unwrap();
        fs::create_dir(root.join("database")).unwrap();
        fs::write(root.join(DATABASE), b"database").unwrap();
        fs::write(with_suffix(&root.join(DATABASE), "-wal"), b"wal").unwrap();
        let target = root.join("copy");
        (Library { _tmp: tmp, root }, target)
    }

    #[test]
    fn a_copy_in_use_survives_sweeps_and_other_reads() {
        let (library, _) = library();
        let cache = library.path().join("cache");
        fs::create_dir(&cache).unwrap();
        let first = take(library.path(), &cache).unwrap();

        assert_eq!(sweep(&cache).unwrap(), 0);
        let second = take(library.path(), &cache).unwrap();
        assert!(first.database().exists() && second.database().exists());

        drop((first, second));
        assert_eq!(fs::read_dir(&cache).unwrap().count(), 0);
    }

    #[test]
    fn a_copy_whose_owner_is_gone_is_swept() {
        let (library, _) = library();
        let cache = library.path().join("cache");
        fs::create_dir(&cache).unwrap();
        let dead = cache.join("photos-db-1-2-3");
        fs::create_dir(&dead).unwrap();
        for name in CONTENTS {
            fs::write(dead.join(name), b"left behind").unwrap();
        }

        assert_eq!(sweep(&cache).unwrap(), 1);
        assert!(!dead.exists());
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
