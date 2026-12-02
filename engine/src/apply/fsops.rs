//! File system steps that cannot follow a symlink or replace a file. Folders are held open and names are
//! looked up in them, so a folder swapped for a symlink meanwhile cannot redirect anything.

use std::ffi::{OsStr, OsString};
use std::fs::{File, FileTimes, Metadata};
use std::io;
use std::os::fd::OwnedFd;
use std::os::unix::fs::MetadataExt;
use std::path::Path;
use std::sync::Arc;

use rustix::fs::{AtFlags, CWD, FileType, Mode, OFlags, RenameFlags};
use rustix::io::Errno;

use super::FileError;
use crate::hash::ContentHash;
use crate::scan::FileStamp;

const FOLDER: OFlags = OFlags::RDONLY.union(OFlags::DIRECTORY).union(OFlags::CLOEXEC);

/// An open folder.
#[derive(Debug, Clone)]
pub(super) struct Dir(Arc<OwnedFd>);

impl Dir {
    /// Opens a path that has already been resolved.
    pub(super) fn open(path: &Path) -> Result<Self, Errno> {
        rustix::fs::openat(CWD, path, FOLDER, Mode::empty()).map(|fd| Self(Arc::new(fd)))
    }

    pub(super) fn child(&self, name: &OsStr) -> Result<Self, Errno> {
        rustix::fs::openat(&*self.0, name, FOLDER | OFlags::NOFOLLOW, Mode::empty()).map(|fd| Self(Arc::new(fd)))
    }

    pub(super) fn create(&self, name: &OsStr) -> Result<(), Errno> {
        rustix::fs::mkdirat(&*self.0, name, Mode::from_raw_mode(0o777))
    }

    pub(super) fn child_or_create(&self, name: &OsStr) -> Result<Self, Errno> {
        match self.create(name) {
            Ok(()) | Err(Errno::EXIST) => self.child(name),
            Err(errno) => Err(errno),
        }
    }

    pub(super) fn descend(&self, folders: &[OsString]) -> Result<Self, Errno> {
        folders.iter().try_fold(self.clone(), |dir, name| dir.child(name))
    }

    pub(super) fn descend_or_create(&self, folders: &[OsString]) -> Result<Self, Errno> {
        folders
            .iter()
            .try_fold(self.clone(), |dir, name| dir.child_or_create(name))
    }

    /// Creates a file that must not exist yet.
    pub(super) fn create_file(&self, name: &OsStr) -> Result<File, Errno> {
        let flags = OFlags::WRONLY | OFlags::CREATE | OFlags::EXCL | OFlags::NOFOLLOW | OFlags::CLOEXEC;
        rustix::fs::openat(&*self.0, name, flags, Mode::from_raw_mode(0o666)).map(File::from)
    }

    /// Makes the names in this folder durable, where the file system can.
    pub(super) fn sync(&self) -> io::Result<()> {
        match rustix::fs::fsync(&*self.0) {
            Ok(()) | Err(Errno::INVAL | Errno::NOTSUP) => Ok(()),
            Err(errno) => Err(errno.into()),
        }
    }
}

/// A name in an open folder.
#[derive(Debug)]
pub(super) struct Spot {
    pub(super) dir: Dir,
    pub(super) name: OsString,
}

/// What is at a [`Spot`].
pub(super) enum Entry {
    File(Spot),
    /// A folder, symlink or anything else.
    Other,
}

impl Spot {
    pub(super) fn new(dir: Dir, name: &OsStr) -> Self {
        Self {
            dir,
            name: name.to_os_string(),
        }
    }

    /// Opens a regular file for reading.
    pub(super) fn open_file(&self) -> Result<File, FileError> {
        // Non-blocking, so that a named pipe cannot hang the caller.
        let flags = OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::CLOEXEC;
        let file = File::from(rustix::fs::openat(&*self.dir.0, &self.name, flags, Mode::empty())?);
        if !file.metadata()?.is_file() {
            return Err(FileError::NotRegular);
        }
        Ok(file)
    }

    /// The file's stamp if it has this size and content, `None` if it has others.
    pub(super) fn holds(&self, size: u64, hash: ContentHash) -> Result<Option<FileStamp>, FileError> {
        let mut file = self.open_file()?;
        let found = stamp(&file.metadata()?);
        let same = found.size == size && ContentHash::copying(&mut file, &mut io::sink())? == hash;
        Ok(same.then_some(found))
    }

    fn unlink(&self) -> Result<(), Errno> {
        rustix::fs::unlinkat(&*self.dir.0, &self.name, AtFlags::empty())
    }

    /// Whether this name still leads to the file with these metadata.
    fn is(&self, metadata: &Metadata) -> bool {
        self.open_file()
            .ok()
            .and_then(|file| file.metadata().ok())
            .is_some_and(|now| (now.dev(), now.ino()) == (metadata.dev(), metadata.ino()))
    }
}

/// Size and mtime, measured as the scan measures them.
pub(super) fn stamp(metadata: &Metadata) -> FileStamp {
    FileStamp {
        size: metadata.len(),
        mtime_nanos: metadata.modified().map_or(i64::MIN, crate::time::unix_nanos),
    }
}

/// What is at `folders/name` below `top`, without creating or following anything. A missing folder on the way
/// means nothing is there; a symlink or file on the way is an error.
pub(super) fn look(top: &Dir, folders: &[OsString], name: &OsStr) -> Result<Option<Entry>, FileError> {
    let dir = match top.descend(folders) {
        Ok(dir) => dir,
        Err(Errno::NOENT) => return Ok(None),
        Err(errno) => return Err(errno.into()),
    };
    match rustix::fs::statat(&*dir.0, name, AtFlags::SYMLINK_NOFOLLOW) {
        Ok(found) if FileType::from_raw_mode(found.st_mode) == FileType::RegularFile => {
            Ok(Some(Entry::File(Spot::new(dir, name))))
        }
        Ok(_) => Ok(Some(Entry::Other)),
        Err(Errno::NOENT) => Ok(None),
        Err(errno) => Err(errno.into()),
    }
}

type Primitive = fn(&Spot, &Spot) -> Result<(), Errno>;

/// The system calls a move is made of; tests substitute ones that fail.
#[derive(Clone, Copy)]
pub(super) struct Primitives {
    /// A rename that fails with `EEXIST` rather than replace anything.
    pub(super) rename: Primitive,
    /// A hard link, which never replaces anything either.
    pub(super) link: Primitive,
}

impl Primitives {
    pub(super) const SYSTEM: Self = Self {
        rename: |from, to| {
            // `renameat2(RENAME_NOREPLACE)` on Linux, `renameatx_np(RENAME_EXCL)` on macOS.
            rustix::fs::renameat_with(&*from.dir.0, &from.name, &*to.dir.0, &to.name, RenameFlags::NOREPLACE)
        },
        link: |from, to| rustix::fs::linkat(&*from.dir.0, &from.name, &*to.dir.0, &to.name, AtFlags::empty()),
    };
}

/// The file system cannot do this at all.
fn unsupported(errno: Errno) -> bool {
    [Errno::NOTSUP, Errno::OPNOTSUPP, Errno::NOSYS, Errno::INVAL].contains(&errno)
}

/// Moves the file at `from`, which must still have the stamp `expected`, to `to`, where nothing may be.
pub(super) fn move_no_replace(
    from: &Spot,
    to: &Spot,
    expected: FileStamp,
    primitives: &Primitives,
) -> Result<(), FileError> {
    if stamp(&from.open_file()?.metadata()?) != expected {
        return Err(FileError::Changed);
    }
    match (primitives.rename)(from, to) {
        Ok(()) => Ok(()),
        Err(Errno::XDEV) => copy_then_remove(from, to),
        Err(errno) if unsupported(errno) => match (primitives.link)(from, to) {
            Ok(()) => remove_linked(from, to),
            Err(errno) if unsupported(errno) || [Errno::XDEV, Errno::PERM, Errno::MLINK].contains(&errno) => {
                copy_then_remove(from, to)
            }
            Err(errno) => Err(errno.into()),
        },
        Err(errno) => Err(errno.into()),
    }
}

/// Removes the old name of a file that was just linked to `to`.
fn remove_linked(from: &Spot, to: &Spot) -> Result<(), FileError> {
    let linked = to.open_file()?.metadata()?;
    // Never remove a name that has come to mean another file.
    if !from.is(&linked) {
        return Err(FileError::Changed);
    }
    from.unlink().map_err(|errno| {
        // Take back the name just added, but only while the file keeps its old one.
        if from.is(&linked) {
            let _ = to.unlink();
        }
        errno.into()
    })
}

/// The last resort: a verified copy into a new file, then removal of the original. Interrupted at any point,
/// the original is intact or the copy is complete.
fn copy_then_remove(from: &Spot, to: &Spot) -> Result<(), FileError> {
    let mut source = from.open_file()?;
    let before = source.metadata()?;
    let mut copy = to.dir.create_file(&to.name)?;
    let created = copy.metadata()?;
    let outcome = (|| {
        let read = ContentHash::copying(&mut source, &mut copy)?;
        // Not every file system takes permissions.
        let _ = copy.set_permissions(before.permissions());
        let mut times = FileTimes::new().set_modified(before.modified()?);
        if let Ok(accessed) = before.accessed() {
            times = times.set_accessed(accessed);
        }
        copy.set_times(times)?;
        copy.sync_all()?;
        if to.holds(before.len(), read)?.is_none() {
            return Err(io::Error::other("the copy differs from the original").into());
        }
        to.dir.sync()?;
        if !from.is(&before) || stamp(&source.metadata()?) != stamp(&before) {
            return Err(FileError::Changed);
        }
        from.unlink()?;
        Ok(())
    })();
    // Withdraw the copy, but only while the original is still there and the copy is the file made here.
    if outcome.is_err() && from.is(&before) && to.is(&created) {
        let _ = to.unlink();
    }
    outcome
}
