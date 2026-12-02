//! Finds the file that holds an asset's picture (PRD P3). What the database says about locations is not
//! trusted: a file is only returned if its canonical path is inside the folder it was looked for in.

use std::collections::HashMap;
use std::fs;
use std::io::{self, ErrorKind};
use std::path::{Component, Path, PathBuf};

use super::{DERIVATIVES, FileKind, LocalFile, ORIGINALS, PhotosError, library_error};
use crate::scan::photo_kind;

const UUID_LEN: usize = 36;

pub(super) struct Found {
    pub file: Option<LocalFile>,
    /// The stored location of the original was not followed.
    pub refused: bool,
}

enum Look {
    File(LocalFile),
    Absent,
    Outside,
}

/// Renditions by UUID.
type Shard = HashMap<String, Vec<PathBuf>>;

pub(super) struct Finder {
    library: PathBuf,
    originals: Option<PathBuf>,
    derivatives: Option<PathBuf>,
    /// Folders of renditions already listed, by the first character of the UUIDs in them.
    shards: HashMap<char, Shard>,
}

impl Finder {
    /// `library` must be canonical.
    pub(super) fn new(library: &Path) -> Result<Self, PhotosError> {
        let folder = |name: &str| {
            let path = library.join(name);
            match canonical(library, &path)? {
                Some(real) if !real.starts_with(library) => Err(PhotosError::OutsideLibrary(path)),
                real => Ok(real),
            }
        };
        Ok(Self {
            library: library.to_path_buf(),
            originals: folder(ORIGINALS)?,
            derivatives: folder(DERIVATIVES)?,
            shards: HashMap::new(),
        })
    }

    /// `uuid` must have passed [`is_uuid`](super::schema::is_uuid).
    pub(super) fn find(&mut self, uuid: &str, directory: &str, filename: &str) -> Result<Found, PhotosError> {
        let original = self.original(directory, filename)?;
        let refused = matches!(original, Look::Outside);
        let file = match original {
            Look::File(file) => Some(file),
            Look::Absent | Look::Outside => self.derivative(uuid)?,
        };
        Ok(Found { file, refused })
    }

    fn original(&self, directory: &str, filename: &str) -> Result<Look, PhotosError> {
        if filename.is_empty() {
            return Ok(Look::Absent);
        }
        let (directory, filename) = (Path::new(directory), Path::new(filename));
        if !is_plain(directory) || !is_plain(filename) || filename.components().count() != 1 {
            return Ok(Look::Outside);
        }
        match &self.originals {
            // Formats that cannot be analysed, such as RAW, are better served by a rendition.
            Some(root) if photo_kind(filename).is_some() => {
                self.look(&root.join(directory).join(filename), root, FileKind::Original)
            }
            _ => Ok(Look::Absent),
        }
    }

    fn derivative(&mut self, uuid: &str) -> Result<Option<LocalFile>, PhotosError> {
        let (Some(root), Some(first)) = (self.derivatives.clone(), uuid.chars().next()) else {
            return Ok(None);
        };
        if !self.shards.contains_key(&first) {
            let shard = self.list(&root, first)?;
            self.shards.insert(first, shard);
        }
        let mut best: Option<LocalFile> = None;
        for path in self.shards.get(&first).and_then(|s| s.get(uuid)).into_iter().flatten() {
            if let Look::File(file) = self.look(path, &root, FileKind::Derivative)? {
                let better = best
                    .as_ref()
                    .is_none_or(|held| (file.size, &held.path) > (held.size, &file.path));
                if better {
                    best = Some(file);
                }
            }
        }
        Ok(best)
    }

    /// Lists `<first>/` and `masters/<first>/`, where file names start with the asset's UUID.
    fn list(&self, root: &Path, first: char) -> Result<Shard, PhotosError> {
        let mut shard = Shard::new();
        let plain = root.join(first.to_string());
        let masters = root.join("masters").join(first.to_string());
        for folder in [plain, masters] {
            let Some(folder) = canonical(&self.library, &folder)?.filter(|real| real.starts_with(root)) else {
                continue;
            };
            let failed = |error| library_error(&self.library, &folder, error);
            let entries = match fs::read_dir(&folder) {
                Ok(entries) => entries,
                Err(error) if is_absence(&error) => continue,
                Err(error) => return Err(failed(error)),
            };
            for entry in entries {
                let name = entry.map_err(failed)?.file_name();
                let Some(name) = name.to_str() else { continue };
                let uuid = name.get(..UUID_LEN);
                let separated = matches!(name.as_bytes().get(UUID_LEN), Some(b'_' | b'.'));
                if let Some(uuid) = uuid
                    && separated
                    && photo_kind(Path::new(name)).is_some()
                {
                    shard.entry(uuid.to_owned()).or_default().push(folder.join(name));
                }
            }
        }
        Ok(shard)
    }

    fn look(&self, path: &Path, root: &Path, kind: FileKind) -> Result<Look, PhotosError> {
        let Some(real) = canonical(&self.library, path)? else {
            return Ok(Look::Absent);
        };
        if !real.starts_with(root) {
            return Ok(Look::Outside);
        }
        let metadata = match fs::metadata(&real) {
            Ok(metadata) => metadata,
            Err(error) if is_absence(&error) => return Ok(Look::Absent),
            Err(error) => return Err(library_error(&self.library, &real, error)),
        };
        if !metadata.is_file() || metadata.len() == 0 {
            return Ok(Look::Absent);
        }
        let mtime = metadata
            .modified()
            .map_err(|e| library_error(&self.library, &real, e))?;
        Ok(Look::File(LocalFile {
            path: real,
            kind,
            size: metadata.len(),
            mtime,
        }))
    }
}

/// Relative, and going nowhere but down.
fn is_plain(path: &Path) -> bool {
    path.components().all(|part| matches!(part, Component::Normal(_)))
}

/// `None` if there is nothing usable at `path`.
fn canonical(library: &Path, path: &Path) -> Result<Option<PathBuf>, PhotosError> {
    match fs::canonicalize(path) {
        Ok(real) => Ok(Some(real)),
        Err(error) if is_absence(&error) => Ok(None),
        Err(error) => Err(library_error(library, path, error)),
    }
}

/// Errors that say something about one stored location, not about the library.
fn is_absence(error: &io::Error) -> bool {
    matches!(
        error.kind(),
        ErrorKind::NotFound | ErrorKind::NotADirectory | ErrorKind::InvalidFilename | ErrorKind::InvalidInput
    ) || error.raw_os_error() == Some(rustix::io::Errno::LOOP.raw_os_error())
}
