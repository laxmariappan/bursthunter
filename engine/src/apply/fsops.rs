//! File system steps that cannot follow a symlink or replace a file. Folders are held open and names are
//! looked up in them, so a folder swapped for a symlink meanwhile cannot redirect anything.

use std::ffi::{OsStr, OsString};
use std::fs::{File, FileTimes, Metadata};
use std::io;
use std::os::fd::OwnedFd;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::MetadataExt;
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::SystemTime;

use rustix::fs::{AtFlags, CWD, FileType, Mode, OFlags, RenameFlags};
use rustix::io::Errno;

use super::FileError;
use crate::hash::ContentHash;
use crate::scan::FileStamp;

const FOLDER: OFlags = OFlags::RDONLY.union(OFlags::DIRECTORY).union(OFlags::CLOEXEC);

/// Starts the name of a copy that is still being written.
pub(super) const PARTIAL: &str = ".bursthunter-part-";
/// Starts the name of the note that an empty file is about to be replaced.
const CLAIM: &str = ".bursthunter-claim-";

/// An open folder, with the folders it was reached through.
#[derive(Debug, Clone)]
pub(super) struct Dir(Arc<Folder>);

#[derive(Debug)]
struct Folder {
    fd: OwnedFd,
    parent: Option<Dir>,
}

impl Dir {
    /// Opens a path that has already been resolved.
    pub(super) fn open(path: &Path) -> Result<Self, Errno> {
        let fd = rustix::fs::openat(CWD, path, FOLDER, Mode::empty())?;
        Ok(Self(Arc::new(Folder { fd, parent: None })))
    }

    fn fd(&self) -> &OwnedFd {
        &self.0.fd
    }

    pub(super) fn child(&self, name: &OsStr) -> Result<Self, Errno> {
        let fd = rustix::fs::openat(self.fd(), name, FOLDER | OFlags::NOFOLLOW, Mode::empty())?;
        let parent = Some(self.clone());
        Ok(Self(Arc::new(Folder { fd, parent })))
    }

    pub(super) fn create(&self, name: &OsStr) -> Result<(), Errno> {
        rustix::fs::mkdirat(self.fd(), name, Mode::from_raw_mode(0o777))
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
        rustix::fs::openat(self.fd(), name, flags, Mode::from_raw_mode(0o666)).map(File::from)
    }

    /// Makes the names in this folder durable, where the file system can.
    pub(super) fn sync(&self) -> io::Result<()> {
        match rustix::fs::fsync(self.fd()) {
            Ok(()) | Err(Errno::INVAL | Errno::NOTSUP) => Ok(()),
            Err(errno) => Err(errno.into()),
        }
    }

    /// [`Dir::sync`] for this folder and all above it, so that newly made folders are not lost.
    fn sync_upwards(&self) -> io::Result<()> {
        self.sync()?;
        self.0.parent.as_ref().map_or(Ok(()), Self::sync_upwards)
    }

    /// Removes what interrupted copies of these contents left here. Only for contents that have just been seen
    /// whole under their real names.
    pub(super) fn remove_partials(&self, contents: &[ContentHash]) -> Result<(), Errno> {
        let prefixes: Vec<String> = contents.iter().map(|&hash| partial_prefix(hash)).collect();
        for entry in rustix::fs::Dir::read_from(self.fd())? {
            let entry = entry?;
            let name = OsStr::from_bytes(entry.file_name().to_bytes());
            if prefixes.iter().any(|p| name.as_bytes().starts_with(p.as_bytes())) {
                Spot::new(self.clone(), name).unlink()?;
            }
        }
        Ok(())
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
        let file = File::from(rustix::fs::openat(self.dir.fd(), &self.name, flags, Mode::empty())?);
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

    pub(super) fn exists(&self) -> Result<bool, Errno> {
        match rustix::fs::statat(self.dir.fd(), &self.name, AtFlags::SYMLINK_NOFOLLOW) {
            Ok(_) => Ok(true),
            Err(Errno::NOENT) => Ok(false),
            Err(errno) => Err(errno),
        }
    }

    /// Whether this is a regular file without a single byte.
    fn is_empty_file(&self) -> bool {
        rustix::fs::statat(self.dir.fd(), &self.name, AtFlags::SYMLINK_NOFOLLOW)
            .is_ok_and(|s| FileType::from_raw_mode(s.st_mode) == FileType::RegularFile && s.st_size == 0)
    }

    /// The note that goes with an empty file claiming this name.
    fn claim(&self) -> Self {
        let name = format!("{CLAIM}{}", short(ContentHash::of(self.name.as_bytes())));
        Self::new(self.dir.clone(), name.as_ref())
    }

    /// A new name, in the same folder, for a copy of `content` on its way to this one.
    fn partial(&self, content: ContentHash) -> Self {
        static COUNTER: AtomicU64 = AtomicU64::new(0);
        let name = format!(
            "{}{}-{}-{}",
            partial_prefix(content),
            std::process::id(),
            crate::time::unix_nanos(SystemTime::now()),
            COUNTER.fetch_add(1, Ordering::Relaxed),
        );
        Self::new(self.dir.clone(), name.as_ref())
    }

    /// Whether this is the empty file that a move interrupted in [`reserve_and_replace`] leaves behind: empty,
    /// and noted as such.
    pub(super) fn is_abandoned_reservation(&self) -> bool {
        self.is_empty_file() && self.claim().exists().unwrap_or(false)
    }

    /// Removes such a file. Anything else stays.
    pub(super) fn clear_abandoned_reservation(&self) -> Result<(), Errno> {
        if self.is_abandoned_reservation() {
            self.unlink()?;
        }
        Ok(())
    }

    /// Whether there is a note claiming this name: under its note's name, an empty regular file, as notes are
    /// written. Anything else under that name is not one of ours.
    pub(super) fn has_note(&self) -> bool {
        self.claim().is_empty_file()
    }

    /// Removes that note. The caller must know that no move to this name is under way or waiting to be undone.
    pub(super) fn remove_note(&self) -> Result<(), Errno> {
        if self.has_note() {
            self.claim().unlink()?;
        }
        Ok(())
    }

    fn unlink(&self) -> Result<(), Errno> {
        rustix::fs::unlinkat(self.dir.fd(), &self.name, AtFlags::empty())
    }

    /// Whether this name still leads to the file with these metadata.
    fn is(&self, metadata: &Metadata) -> bool {
        self.open_file()
            .ok()
            .and_then(|file| file.metadata().ok())
            .is_some_and(|now| (now.dev(), now.ino()) == (metadata.dev(), metadata.ino()))
    }
}

fn short(hash: ContentHash) -> String {
    let mut text = hash.to_string();
    text.truncate(16);
    text
}

fn partial_prefix(content: ContentHash) -> String {
    format!("{PARTIAL}{}-", short(content))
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
    match rustix::fs::statat(dir.fd(), name, AtFlags::SYMLINK_NOFOLLOW) {
        Ok(found) if FileType::from_raw_mode(found.st_mode) == FileType::RegularFile => {
            Ok(Some(Entry::File(Spot::new(dir, name))))
        }
        Ok(_) => Ok(Some(Entry::Other)),
        Err(Errno::NOENT) => Ok(None),
        Err(errno) => Err(errno.into()),
    }
}

type Primitive = fn(&Spot, &Spot) -> Result<(), Errno>;

/// The steps a move is made of; tests substitute ones that fail.
#[derive(Clone, Copy)]
pub(super) struct Primitives {
    /// A rename that fails with `EEXIST` rather than replace anything.
    pub(super) rename: Primitive,
    /// A hard link, which never replaces anything either.
    pub(super) link: Primitive,
    /// A plain rename, which does replace: only ever over an empty file this module has just made.
    pub(super) replace: Primitive,
    /// Copies the content, returning its hash.
    pub(super) copy: fn(&mut File, &mut File) -> io::Result<ContentHash>,
}

impl Primitives {
    pub(super) const SYSTEM: Self = Self {
        rename: |from, to| {
            // `renameat2(RENAME_NOREPLACE)` on Linux, `renameatx_np(RENAME_EXCL)` on macOS.
            rustix::fs::renameat_with(from.dir.fd(), &from.name, to.dir.fd(), &to.name, RenameFlags::NOREPLACE)
        },
        link: |from, to| rustix::fs::linkat(from.dir.fd(), &from.name, to.dir.fd(), &to.name, AtFlags::empty()),
        replace: |from, to| rustix::fs::renameat(from.dir.fd(), &from.name, to.dir.fd(), &to.name),
        copy: |from, to| ContentHash::copying(from, to),
    };
}

/// The file system cannot do this at all.
fn unsupported(errno: Errno) -> bool {
    [Errno::NOTSUP, Errno::OPNOTSUPP, Errno::NOSYS, Errno::INVAL].contains(&errno)
}

/// There are no hard links to be had here.
fn unlinkable(errno: Errno) -> bool {
    unsupported(errno) || [Errno::PERM, Errno::MLINK].contains(&errno)
}

/// Moves the file at `from`, which must still have the stamp `expected` and the content `hash`, to `to`, where
/// nothing may be. At no point does `to` show part of the file.
pub(super) fn move_no_replace(
    from: &Spot,
    to: &Spot,
    expected: FileStamp,
    hash: ContentHash,
    primitives: &Primitives,
) -> Result<(), FileError> {
    if stamp(&from.open_file()?.metadata()?) != expected {
        return Err(FileError::Changed);
    }
    match (primitives.rename)(from, to) {
        Ok(()) => Ok(()),
        Err(Errno::XDEV) => copy_then_remove(from, to, hash, primitives),
        Err(errno) if unsupported(errno) => match (primitives.link)(from, to) {
            Ok(()) => remove_linked(from, to),
            Err(Errno::XDEV) => copy_then_remove(from, to, hash, primitives),
            Err(errno) if unlinkable(errno) => reserve_and_replace(from, to, primitives),
            Err(errno) => Err(errno.into()),
        },
        Err(errno) => Err(errno.into()),
    }
}

/// Moves `from` to `to` on a file system with neither a rename that refuses to replace nor hard links (exFAT):
/// an empty file claims the name, which fails if anything is there, and is then renamed over. A move interrupted
/// in between leaves that empty file and a note saying what it is; `from` is untouched. Another program writing
/// into the empty file within that instant is not protected against.
fn reserve_and_replace(from: &Spot, to: &Spot, primitives: &Primitives) -> Result<(), FileError> {
    let claim = to.claim();
    match claim.dir.create_file(&claim.name) {
        Ok(_) | Err(Errno::EXIST) => {}
        Err(errno) => return Err(errno.into()),
    }
    let outcome = (|| {
        claim.dir.sync()?;
        drop(to.dir.create_file(&to.name)?);
        // Only a file without a byte in it is ever replaced.
        if !to.is_empty_file() {
            return Err(FileError::Exists);
        }
        (primitives.replace)(from, to).map_err(|errno| {
            if to.is_empty_file() {
                let _ = to.unlink();
            }
            errno.into()
        })
    })();
    let _ = claim.unlink();
    outcome
}

/// Removes the old name of a file that was just linked to `to`.
fn remove_linked(from: &Spot, to: &Spot) -> Result<(), FileError> {
    let linked = to.open_file()?.metadata()?;
    // Never remove a name that has come to mean another file.
    if !from.is(&linked) {
        return Err(FileError::Changed);
    }
    to.dir.sync_upwards()?;
    from.unlink().map_err(|errno| {
        // Take back the name just added, but only while the file keeps its old one.
        if from.is(&linked) {
            let _ = to.unlink();
        }
        errno.into()
    })
}

/// For another device: the file is copied under a temporary name, verified, given its real name, and only then
/// removed from its old place. Interrupted at any point, the original is intact or the copy is complete.
fn copy_then_remove(from: &Spot, to: &Spot, hash: ContentHash, primitives: &Primitives) -> Result<(), FileError> {
    let mut source = from.open_file()?;
    let before = source.metadata()?;
    // Nothing is copied that could not be put in place anyway.
    if to.exists()? {
        return Err(FileError::Exists);
    }
    let partial = to.partial(hash);
    let mut copy = partial.dir.create_file(&partial.name)?;
    let mut published = false;
    let outcome = (|| {
        let unchanged = |source: &File| -> Result<(), FileError> {
            if from.is(&before) && stamp(&source.metadata()?) == stamp(&before) {
                Ok(())
            } else {
                Err(FileError::Changed)
            }
        };
        if (primitives.copy)(&mut source, &mut copy)? != hash {
            return Err(FileError::Changed);
        }
        preserve(&copy, &before)?;
        copy.sync_all()?;
        if partial.holds(before.len(), hash)?.is_none() {
            return Err(io::Error::other("the copy differs from the original").into());
        }
        unchanged(&source)?;
        publish(&partial, to, primitives)?;
        published = true;
        // The new name, and any folders made for it, must be on disk before the old one goes.
        to.dir.sync_upwards()?;
        // A full flush: on macOS only this empties the drive's cache.
        copy.sync_all()?;
        unchanged(&source)?;
        from.unlink()?;
        Ok(())
    })();
    // Withdraw what was made here, but never while it might be the only whole copy.
    if outcome.is_err() && from.is(&before) {
        let _ = partial.unlink();
        if published && to.holds(before.len(), hash).is_ok_and(|found| found.is_some()) {
            let _ = to.unlink();
        }
    }
    outcome
}

/// Gives a finished copy its real name without replacing anything.
fn publish(partial: &Spot, to: &Spot, primitives: &Primitives) -> Result<(), FileError> {
    match (primitives.rename)(partial, to) {
        Ok(()) => Ok(()),
        Err(errno) if unsupported(errno) => match (primitives.link)(partial, to) {
            Ok(()) => {
                // A leftover second name is tidied up by the caller.
                let _ = partial.unlink();
                Ok(())
            }
            Err(errno) if unlinkable(errno) => reserve_and_replace(partial, to, primitives),
            Err(errno) => Err(errno.into()),
        },
        Err(errno) => Err(errno.into()),
    }
}

/// Gives a copy the permissions and times of the original.
fn preserve(copy: &File, original: &Metadata) -> io::Result<()> {
    // Not every file system takes permissions.
    let _ = copy.set_permissions(original.permissions());
    let mut times = FileTimes::new().set_modified(original.modified()?);
    if let Ok(accessed) = original.accessed() {
        times = times.set_accessed(accessed);
    }
    #[cfg(target_os = "macos")]
    if let Ok(created) = original.created() {
        use std::os::macos::fs::FileTimesExt;
        // Not every file system can set the creation date.
        if copy.set_times(times.set_created(created)).is_ok() {
            return Ok(());
        }
    }
    copy.set_times(times)
}
