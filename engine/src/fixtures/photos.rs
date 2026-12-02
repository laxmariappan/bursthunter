//! A fake Photos library for tests: a database with the table and column names that
//! [`crate::photos_source`] reads, plus `originals/` and `resources/derivatives/`. It follows the public
//! descriptions of the real thing (see "Photos schema" in `docs/DECISIONS.md`) and is no proof of them.
//!
//! This writer is separate from the folder fixtures' because it has to create a `*.photoslibrary`. It only ever
//! creates a **new** one, in a temporary directory or under `.bursthunter-data/fixtures/`.

use std::collections::BTreeMap;
use std::env;
use std::fs;
use std::io::ErrorKind;
use std::path::{Component, Path, PathBuf};

use rusqlite::{Connection, params};

use super::destination::{self, Destination, io};
use super::{Expected, FixtureError};
use crate::paths;
use crate::photos_source::{AssetTable, CORE_DATA_EPOCH_SECS, DATABASE, DERIVATIVES, ORIGINALS};

/// Name of every fake library.
pub const FAKE_LIBRARY: &str = "Fake.photoslibrary";

/// One row of the asset table. The text fields are stored as given, however hostile.
#[derive(Debug, Clone)]
pub struct FakeAsset {
    pub uuid: String,
    pub directory: String,
    pub filename: String,
    /// Milliseconds since the Unix epoch.
    pub captured_at_ms: i64,
    pub modified_at_ms: i64,
    pub width: u32,
    pub height: u32,
    pub trashed: bool,
    pub hidden: bool,
    /// `ZKIND`: 0 photo, 1 video.
    pub kind: i64,
}

impl FakeAsset {
    /// A visible photo with a made-up UUID that differs for every `number`, filed the way Photos does it.
    pub fn photo(number: u32, captured_at_ms: i64) -> Self {
        let first = char::from(b"0123456789ABCDEF"[number as usize % 16]);
        let uuid = format!("{first}0000000-0000-4000-8000-{number:012X}");
        Self {
            directory: first.to_string(),
            filename: format!("{uuid}.jpeg"),
            uuid,
            captured_at_ms,
            modified_at_ms: captured_at_ms,
            width: 4032,
            height: 3024,
            trashed: false,
            hidden: false,
            kind: 0,
        }
    }

    /// Where the original belongs, relative to the library.
    pub fn original(&self) -> String {
        format!("{ORIGINALS}/{}/{}", self.directory, self.filename)
    }

    /// Where a rendition belongs, relative to the library; `suffix` is for example `_1_105_c.jpeg`.
    pub fn derivative(&self, suffix: &str) -> String {
        let first = self.uuid.get(..1).unwrap_or("0");
        format!("{DERIVATIVES}/{first}/{}{suffix}", self.uuid)
    }

    /// Like [`FakeAsset::derivative`], in the `masters` folder.
    pub fn master_derivative(&self, suffix: &str) -> String {
        let first = self.uuid.get(..1).unwrap_or("0");
        format!("{DERIVATIVES}/masters/{first}/{}{suffix}", self.uuid)
    }
}

/// A fake library being filled. While this value lives, its database has an open writer and rows that are only
/// in the `-wal`, like a library that Photos is using.
pub struct FakeLibrary {
    files: Destination,
    root: PathBuf,
    table: AssetTable,
    database: Connection,
}

impl FakeLibrary {
    /// Like [`FakeLibrary::create`], holding the photos of a folder made by [`generate`](super::generate) as
    /// originals with their capture times as asset dates. The new files' mtimes are not those times. Also
    /// returns the fixture's `rel_path` for every UUID.
    pub fn from_fixtures(
        parent: &Path,
        table: AssetTable,
        folder: &Path,
    ) -> Result<(Self, BTreeMap<String, String>), FixtureError> {
        let expected = Expected::load(folder)?;
        let library = Self::create(parent, table)?;
        let mut names = BTreeMap::new();
        for (number, file) in (0..).zip(&expected.files) {
            let source = folder.join(&file.rel_path);
            let bytes = fs::read(&source).map_err(io(&source))?;
            let mut asset = FakeAsset::photo(number, file.captured_at_ms);
            if let Some(extension) = source.extension().and_then(|e| e.to_str()) {
                asset.filename = format!("{}.{extension}", asset.uuid);
            }
            (asset.width, asset.height) = (file.width, file.height);
            library.add_asset(&asset)?;
            library.add_file(&asset.original(), &bytes)?;
            names.insert(asset.uuid, file.rel_path.clone());
        }
        Ok((library, names))
    }

    /// Creates `parent/`[`FAKE_LIBRARY`]. Fails if it is there already.
    pub fn create(parent: &Path, table: AssetTable) -> Result<Self, FixtureError> {
        let home = env::var_os("HOME").map(PathBuf::from);
        Self::create_for(parent, table, home.as_deref())
    }

    fn create_for(parent: &Path, table: AssetTable, home: Option<&Path>) -> Result<Self, FixtureError> {
        let parent = allowed(parent, home)?;
        fs::create_dir_all(&parent).map_err(io(&parent))?;
        // Again, now that all of it exists.
        let root = allowed(&parent, home)?.join(FAKE_LIBRARY);
        fs::create_dir(&root).map_err(|error| match error.kind() {
            ErrorKind::AlreadyExists => FixtureError::WouldOverwrite(root.clone()),
            _ => io(&root)(error),
        })?;
        for folder in ["database", ORIGINALS, DERIVATIVES] {
            fs::create_dir_all(root.join(folder)).map_err(io(&root))?;
        }
        let database = Connection::open(root.join(DATABASE))?;
        database.query_row("PRAGMA journal_mode = WAL", [], |_| Ok(()))?;
        database.execute_batch(&format!(
            "CREATE TABLE {} (
                Z_PK INTEGER PRIMARY KEY, Z_ENT INTEGER, Z_OPT INTEGER,
                ZUUID VARCHAR, ZDIRECTORY VARCHAR, ZFILENAME VARCHAR,
                ZDATECREATED TIMESTAMP, ZMODIFICATIONDATE TIMESTAMP,
                ZWIDTH INTEGER, ZHEIGHT INTEGER,
                ZTRASHEDSTATE INTEGER, ZHIDDEN INTEGER, ZKIND INTEGER
            );
            PRAGMA wal_checkpoint(TRUNCATE);
            PRAGMA wal_autocheckpoint = 0;",
            table.name()
        ))?;
        Ok(Self {
            files: Destination::at(root.clone()),
            root,
            table,
            database,
        })
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    /// Adds a row; no files.
    pub fn add_asset(&self, asset: &FakeAsset) -> Result<(), FixtureError> {
        let seconds = |millis: i64| millis as f64 / 1000.0 - CORE_DATA_EPOCH_SECS as f64;
        self.database.execute(
            &format!(
                "INSERT INTO {} (ZUUID, ZDIRECTORY, ZFILENAME, ZDATECREATED, ZMODIFICATIONDATE, ZWIDTH, ZHEIGHT,
                    ZTRASHEDSTATE, ZHIDDEN, ZKIND) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
                self.table.name()
            ),
            params![
                asset.uuid,
                asset.directory,
                asset.filename,
                seconds(asset.captured_at_ms),
                seconds(asset.modified_at_ms),
                asset.width,
                asset.height,
                asset.trashed,
                asset.hidden,
                asset.kind,
            ],
        )?;
        Ok(())
    }

    /// Writes a new file at `rel_path` (`/` separated), which must stay inside the library.
    pub fn add_file(&self, rel_path: &str, bytes: &[u8]) -> Result<PathBuf, FixtureError> {
        let plain = Path::new(rel_path)
            .components()
            .all(|part| matches!(part, Component::Normal(_)));
        if !plain || rel_path.is_empty() {
            return Err(FixtureError::ForbiddenDestination {
                path: PathBuf::from(rel_path),
                reason: "it is not a plain path inside the fake library",
            });
        }
        self.files.write(rel_path, bytes)
    }
}

/// The physical location of `parent`, or an error if no fake library may be created there.
fn allowed(parent: &Path, home: Option<&Path>) -> Result<PathBuf, FixtureError> {
    // Refuses ~/Pictures and anything inside a Photos library.
    let resolved = destination::check(parent, home)?;
    let temp = paths::resolve(&env::temp_dir()).map_err(|(at, source)| io(&at)(source))?;
    let parts: Vec<_> = resolved.components().map(Component::as_os_str).collect();
    let in_fixtures = parts
        .windows(2)
        .any(|pair| pair[0] == ".bursthunter-data" && pair[1] == "fixtures");
    if resolved.starts_with(&temp) || in_fixtures {
        Ok(resolved)
    } else {
        Err(FixtureError::ForbiddenDestination {
            path: resolved,
            reason: "it is neither a temporary directory nor under .bursthunter-data/fixtures",
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // A made-up home: if the guard ever fails, nothing of the user's is written to.
    #[test]
    fn no_fake_library_is_created_in_pictures() {
        let home = tempfile::tempdir().unwrap();
        let pictures = home.path().join("Pictures");
        fs::create_dir(&pictures).unwrap();
        for parent in [pictures.clone(), pictures.join("deeper")] {
            let result = FakeLibrary::create_for(&parent, AssetTable::Asset, Some(home.path()));
            assert!(matches!(result, Err(FixtureError::ForbiddenDestination { .. })));
        }
        assert_eq!(fs::read_dir(pictures).unwrap().count(), 0);
    }
}
