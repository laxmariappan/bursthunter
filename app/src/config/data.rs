//! Where BurstHunter keeps its own files: the database, thumbnails, copies of the Photos database and the
//! application key. Read it with `Section<DataDir>`, or `laravel::config().section::<DataDir>()`.

use std::fs::{self, File, OpenOptions};
use std::io::{self, ErrorKind, Write};
use std::path::{Path, PathBuf};

use bursthunter_engine::scan::leads_into_photos_library;
use laravel::config::{Config, Env};
use laravel::crypt::{Cipher, Encrypter};

pub const OVERRIDE: &str = "BURSTHUNTER_DATA_DIR";
/// The repository root's data directory, relative to the application's base path.
const DEVELOPMENT: &str = "../.bursthunter-data";
/// Says that BurstHunter may take over a folder that was named in [`OVERRIDE`].
const MARKER: &str = ".bursthunter-data-dir";
const KEY: &str = "app.key";

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Build {
    Debug,
    Release,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Platform {
    MacOs,
    /// Linux and others that follow the XDG base directories.
    Xdg,
}

#[derive(Clone, Debug)]
pub struct DataDir {
    /// Empty if no location could be worked out, which also stops the application from starting.
    root: PathBuf,
    /// Named by the user, so it may be a folder that is not ours.
    chosen: bool,
}

#[derive(Debug, thiserror::Error)]
pub enum DataDirError {
    #[error("there is nowhere to keep data: set {OVERRIDE} to a folder")]
    Unset,
    #[error("will not keep data in {0}: it is inside a Photos library")]
    InPhotosLibrary(PathBuf),
    #[error("will not use {0}: it holds other files. Point {OVERRIDE} at a new or empty folder")]
    NotOurs(PathBuf),
    #[error("cannot use {path}: {source}")]
    Io { path: PathBuf, source: io::Error },
    #[error("the application key could not be loaded at first; start BurstHunter again")]
    KeyNotLoaded,
}

/// Sets the section, and supplies `APP_KEY` from the data directory when the environment has none.
pub fn apply(config: &mut Config, env: &Env) {
    let data = DataDir::from_env(env);
    if config.app.key.is_none() {
        // A failure is reported when the application boots, which asks again.
        config.app.key = data.prepare().and_then(|()| data.app_key(config.app.cipher)).ok();
    }
    config.set(data);
}

impl DataDir {
    pub fn from_env(env: &Env) -> Self {
        let build = if cfg!(debug_assertions) {
            Build::Debug
        } else {
            Build::Release
        };
        let platform = if cfg!(target_os = "macos") {
            Platform::MacOs
        } else {
            Platform::Xdg
        };
        Self::resolve(env, build, platform)
    }

    /// [`OVERRIDE`] if set; otherwise the repository's data directory for a debug build, and the platform's
    /// application data directory for a release build.
    pub fn resolve(env: &Env, build: Build, platform: Platform) -> Self {
        let chosen = env.get::<PathBuf>(OVERRIDE);
        let is_chosen = chosen.is_some();
        let root = chosen.or_else(|| match build {
            Build::Debug => Some(PathBuf::from(DEVELOPMENT)),
            Build::Release => platform_dir(env, platform),
        });
        let base = env
            .get::<PathBuf>("APP_BASE_PATH")
            .unwrap_or_else(|| PathBuf::from("."));
        let root = match root {
            Some(root) => base.join(root),
            None => PathBuf::from(env.require::<String>(OVERRIDE)),
        };
        Self {
            root,
            chosen: is_chosen,
        }
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    pub fn database(&self) -> PathBuf {
        self.root.join("bursthunter.sqlite")
    }

    /// The `ThumbCache` directory of one library. The engine keeps the JPEG conversions of HEIC photos here too.
    pub fn thumbs(&self, library_id: i64) -> PathBuf {
        self.all_thumbs().join(library_id.to_string())
    }

    /// The cache directory to give `photos_source`, for its temporary copies of the Photos database.
    pub fn photos_db_cache(&self) -> PathBuf {
        self.root.join("photos-db")
    }

    /// Locked while a library is being scanned or regrouped. [`prepare`](Self::prepare) comes first.
    pub fn library_lock(&self, library_id: i64) -> PathBuf {
        self.root.join(format!("library-{library_id}.lock"))
    }

    pub fn app_key_file(&self) -> PathBuf {
        self.root.join(KEY)
    }

    /// Creates the directories, readable by their owner only. Safe to repeat.
    pub fn prepare(&self) -> Result<(), DataDirError> {
        let root = &self.root;
        if root.as_os_str().is_empty() {
            return Err(DataDirError::Unset);
        }
        if leads_into_photos_library(root).map_err(failed(root))? {
            return Err(DataDirError::InPhotosLibrary(root.clone()));
        }
        create_private(root)?;
        if self.chosen && !is_ours(root).map_err(failed(root))? {
            return Err(DataDirError::NotOurs(root.clone()));
        }
        restrict(root).map_err(failed(root))?;
        let marker = root.join(MARKER);
        OpenOptions::new()
            .append(true)
            .create(true)
            .open(&marker)
            .map_err(failed(&marker))?;
        create_private(&self.all_thumbs())?;
        create_private(&self.photos_db_cache())
    }

    /// The key kept in this directory, made on first use. [`prepare`](Self::prepare) comes first.
    pub fn app_key(&self, cipher: Cipher) -> Result<String, DataDirError> {
        let path = self.app_key_file();
        // The server and the queue worker may start together: they must end up with the same key.
        let folder = File::open(&self.root).map_err(failed(&self.root))?;
        folder.lock().map_err(failed(&self.root))?;
        match fs::read_to_string(&path) {
            Ok(key) if !key.trim().is_empty() => return Ok(key.trim().to_owned()),
            Ok(_) => {}
            Err(error) if error.kind() == ErrorKind::NotFound => {}
            Err(error) => return Err(failed(&path)(error)),
        }
        let key = Encrypter::generate_key(cipher);
        write_private(&path, &key).map_err(failed(&path))?;
        Ok(key)
    }

    fn all_thumbs(&self) -> PathBuf {
        self.root.join("thumbs")
    }
}

fn platform_dir(env: &Env, platform: Platform) -> Option<PathBuf> {
    let absolute = |name| env.get::<PathBuf>(name).filter(|path| path.is_absolute());
    match platform {
        Platform::MacOs => Some(absolute("HOME")?.join("Library/Application Support/BurstHunter")),
        Platform::Xdg => absolute("XDG_DATA_HOME")
            .or_else(|| Some(absolute("HOME")?.join(".local/share")))
            .map(|data| data.join("bursthunter")),
    }
}

fn failed(path: &Path) -> impl FnOnce(io::Error) -> DataDirError {
    let path = path.to_path_buf();
    move |source| DataDirError::Io { path, source }
}

fn create_private(dir: &Path) -> Result<(), DataDirError> {
    let mut builder = fs::DirBuilder::new();
    builder.recursive(true);
    #[cfg(unix)]
    std::os::unix::fs::DirBuilderExt::mode(&mut builder, 0o700);
    builder.create(dir).map_err(failed(dir))
}

fn is_ours(dir: &Path) -> io::Result<bool> {
    // Emptiness first: another process that is setting the folder up writes the marker before anything else.
    Ok(fs::read_dir(dir)?.next().is_none() || dir.join(MARKER).is_file())
}

fn restrict(dir: &Path) -> io::Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if fs::metadata(dir)?.permissions().mode() & 0o777 != 0o700 {
            fs::set_permissions(dir, fs::Permissions::from_mode(0o700))?;
        }
    }
    Ok(())
}

/// Replaces `path` in one step with a file that only its owner can read.
fn write_private(path: &Path, contents: &str) -> io::Result<()> {
    let temporary = path.with_extension("new");
    match fs::remove_file(&temporary) {
        Err(error) if error.kind() != ErrorKind::NotFound => return Err(error),
        _ => {}
    }
    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    let mut file = options.open(&temporary)?;
    file.write_all(contents.as_bytes())?;
    file.sync_all()?;
    fs::rename(&temporary, path)
}
