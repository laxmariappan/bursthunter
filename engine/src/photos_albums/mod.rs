//! Apply and undo for Photos libraries (PRD P5, P6): photos are put into new albums; undo removes those albums.
//! **No photo is ever moved, changed or deleted.**
//!
//! - Every script is a constant file in `scripts/`. Data reaches it only as `argv`, never as script text, so
//!   there is nothing to escape or inject.
//! - The only script that removes anything removes one album, found by the id Photos returned when BurstHunter
//!   created it, and only while its name still starts with [`NAME_PREFIX`]. A user's album with the same name
//!   has another id.
//! - The builders ([`create_script`], [`add_script`], [`delete_script`]) are pure; running is behind
//!   [`ScriptRunner`].
//!
//! Photos scripts act on whichever library Photos has open. Unverified against a real library: see
//! "Photos albums" in `docs/DECISIONS.md`.

mod runner;

use std::collections::HashSet;
use std::fmt;
use std::io::{self, ErrorKind};
use std::str::FromStr;

use serde::{Deserialize, Serialize};

use crate::photos_source::is_uuid;

pub use jiff::civil::Date;
#[cfg(test)]
use runner::EVENT_TIMEOUT;
pub use runner::{Osascript, Script, ScriptOutput, ScriptRunner};

/// Starts the name of every album BurstHunter creates. The scripts check it too.
pub const NAME_PREFIX: &str = "BurstHunter \u{2013} ";
/// Most photos added by one script.
pub const CHUNK: usize = 200;

const CREATE: &str = include_str!("scripts/create_album.applescript");
const ADD: &str = include_str!("scripts/add_items.applescript");
const DELETE: &str = include_str!("scripts/delete_album.applescript");

// AppleScript error numbers.
const NOT_AUTHORIZED: i32 = -1743;
const EVENT_TIMED_OUT: i32 = -1712;
const NOT_RUNNING: i32 = -600;
const CONNECTION_INVALID: i32 = -609;
// Raised by our scripts.
const NOT_OUR_ALBUM: i32 = 9001;
const ALBUM_GONE: i32 = 9002;

/// A value that was not accepted. The value itself is left out: it may be personal.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error("not a valid {0}")]
pub struct Invalid(&'static str);

/// The UUID of an asset, as in [`Asset::uuid`](crate::photos_source::Asset::uuid).
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct AssetId(String);

impl AssetId {
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl FromStr for AssetId {
    type Err = Invalid;

    fn from_str(text: &str) -> Result<Self, Invalid> {
        if is_uuid(text) {
            Ok(Self(text.to_owned()))
        } else {
            Err(Invalid("asset UUID"))
        }
    }
}

/// The id Photos gave an album: letters, digits, `-` and `/`.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct AlbumId(String);

impl AlbumId {
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl TryFrom<String> for AlbumId {
    type Error = Invalid;

    fn try_from(text: String) -> Result<Self, Invalid> {
        let plain = |byte: u8| byte.is_ascii_alphanumeric() || byte == b'-' || byte == b'/';
        let starts_well = text.bytes().next().is_some_and(|byte| byte.is_ascii_alphanumeric());
        if starts_well && text.len() <= 128 && text.bytes().all(plain) {
            Ok(Self(text))
        } else {
            Err(Invalid("album id"))
        }
    }
}

impl From<AlbumId> for String {
    fn from(id: AlbumId) -> Self {
        id.0
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AlbumKind {
    /// The rejects, for the user to look through and delete in Photos.
    Review,
    /// The keepers.
    Best,
}

impl AlbumKind {
    /// The name asked for. Photos may get a ` (2)`, ` (3)`… after it if that is taken.
    pub fn album_name(self, date: Date) -> String {
        let kind = match self {
            Self::Review => "Review",
            Self::Best => "Best",
        };
        format!("{NAME_PREFIX}{kind} {date}")
    }
}

/// An album BurstHunter made. Store it: [`undo`] needs it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CreatedAlbum {
    pub id: AlbumId,
    pub name: String,
    pub kind: AlbumKind,
}

/// The date in the machine's time zone at `unix_seconds`, for the names of albums. `None` if out of range.
pub fn local_date(unix_seconds: i64) -> Option<Date> {
    let instant = jiff::Timestamp::from_second(unix_seconds).ok()?;
    Some(instant.to_zoned_datetime(jiff::tz::TimeZone::system()).date())
}

pub fn create_script(kind: AlbumKind, date: Date) -> Script {
    Script::new(CREATE, vec![kind.album_name(date)])
}

/// One script per [`CHUNK`] of `assets`.
pub fn add_script<'a>(album: &'a AlbumId, assets: &'a [AssetId]) -> impl Iterator<Item = Script> + 'a {
    assets.chunks(CHUNK).map(|chunk| {
        let args = std::iter::once(album.as_str()).chain(chunk.iter().map(AssetId::as_str));
        Script::new(ADD, args.map(str::to_owned).collect())
    })
}

pub fn delete_script(album: &AlbumId) -> Script {
    Script::new(DELETE, vec![album.as_str().to_owned()])
}

/// Why one script failed.
#[derive(Debug, thiserror::Error)]
pub enum ScriptError {
    /// PRD P5: the user refused, or has not yet allowed, Automation.
    #[error("not allowed to control Photos: allow it in System Settings, Privacy & Security, Automation")]
    NotAuthorized,
    #[error("Photos did not respond in time")]
    NotResponding,
    #[error("the album is not in the library Photos has open")]
    AlbumGone,
    #[error("the album no longer has a BurstHunter name")]
    NotOurAlbum,
    #[error("the Photos script failed{}", .code.map(|c| format!(" (error {c})")).unwrap_or_default())]
    Failed { code: Option<i32> },
    #[error("the Photos script gave an unexpected reply")]
    BadReply,
    #[error("cannot run the Photos script: {0}")]
    Run(io::Error),
}

/// Runs `script` and returns what it replied. Its error text is dropped apart from the number, as it can quote
/// ids and names.
fn run(runner: &dyn ScriptRunner, script: &Script) -> Result<String, ScriptError> {
    let output = runner.run(script).map_err(|error| match error.kind() {
        ErrorKind::TimedOut => ScriptError::NotResponding,
        _ => ScriptError::Run(error),
    })?;
    if output.success {
        let mut reply = output.stdout;
        if reply.ends_with('\n') {
            reply.pop();
        }
        return Ok(reply);
    }
    Err(match error_number(&output.stderr) {
        Some(NOT_AUTHORIZED) => ScriptError::NotAuthorized,
        Some(EVENT_TIMED_OUT | NOT_RUNNING | CONNECTION_INVALID) => ScriptError::NotResponding,
        Some(NOT_OUR_ALBUM) => ScriptError::NotOurAlbum,
        Some(ALBUM_GONE) => ScriptError::AlbumGone,
        code => ScriptError::Failed { code },
    })
}

/// The number in `…: execution error: <text> (<number>)`.
fn error_number(stderr: &str) -> Option<i32> {
    let (_, number) = stderr.trim_end().strip_suffix(')')?.rsplit_once('(')?;
    number.parse().ok()
}

/// What happened to one album during [`apply`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AlbumResult {
    pub album: CreatedAlbum,
    pub requested: usize,
    /// Photos in chunks that succeeded, less those not found. After a failure, the failed chunk may have been
    /// added in part or even in full without being counted.
    pub added: usize,
    /// Photos that Photos does not know (deleted since the scan, or another library is open).
    pub not_found: Vec<AssetId>,
}

impl AlbumResult {
    /// Every photo was asked for and Photos knew none, so nothing was put into the album.
    pub fn nothing_found(&self) -> bool {
        self.requested > 0 && self.not_found.len() == self.requested
    }
}

/// A group of similar photos as [`apply`] takes it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Pick {
    pub keepers: Vec<AssetId>,
    pub rejects: Vec<AssetId>,
}

/// The albums that exist now, whether or not [`apply`] got to the end.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ApplyReport {
    pub albums: Vec<AlbumResult>,
    /// Indices of the picks whose rejects were not asked for, because Photos knew none of their keepers.
    pub left_alone: Vec<usize>,
}

impl ApplyReport {
    /// Photos knew none of the photos for any album: most likely it has another library open than the one that
    /// was scanned. Tell the user, and offer [`remove_empty`].
    pub fn nothing_found(&self) -> bool {
        !self.albums.is_empty() && self.albums.iter().all(AlbumResult::nothing_found)
    }
}

#[derive(Debug)]
pub enum ApplyFailure {
    /// If this happened while creating an album, an empty one may have been left behind, unknown to us.
    Script(ScriptError),
    /// The caller could not note an album down, so nothing was added to it. `removed` says whether the empty
    /// album could be taken away again; if not, it is in the report.
    NotRecorded { source: io::Error, removed: bool },
}

impl fmt::Display for ApplyFailure {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Script(error) => error.fmt(f),
            Self::NotRecorded { source, .. } => write!(f, "the new album could not be recorded: {source}"),
        }
    }
}

/// [`apply`] stopped early. `report` has everything it created, for [`undo`].
#[derive(Debug, thiserror::Error)]
#[error("{failure}")]
pub struct ApplyError {
    pub failure: ApplyFailure,
    pub report: ApplyReport,
}

/// Creates a best album with the keepers of `picks`, then a review album with their rejects; no album for an empty
/// list.
///
/// The keepers go first: the rejects of a pick are only added if Photos knows at least one of its keepers, so that
/// the review album, which the user is meant to empty, never gets a whole group. The other picks are listed in
/// [`ApplyReport::left_alone`]. If adding the keepers fails, no review album is made.
///
/// `record` is given each album as soon as it exists and **before** anything is added to it, so that [`undo`]
/// stays possible if the process dies. If it fails, apply stops. Blocks, possibly for minutes.
pub fn apply(
    runner: &dyn ScriptRunner,
    date: Date,
    picks: &[Pick],
    mut record: impl FnMut(&CreatedAlbum) -> io::Result<()>,
) -> Result<ApplyReport, ApplyError> {
    let mut report = ApplyReport::default();
    let keepers: Vec<AssetId> = picks.iter().flat_map(|pick| pick.keepers.iter().cloned()).collect();
    if !keepers.is_empty()
        && let Err(failure) = fill(runner, AlbumKind::Best, date, &keepers, &mut record, &mut report)
    {
        return Err(ApplyError { failure, report });
    }

    let unknown: HashSet<&AssetId> = report.albums.iter().flat_map(|result| &result.not_found).collect();
    let mut rejects = Vec::new();
    let mut left_alone = Vec::new();
    for (index, pick) in picks.iter().enumerate().filter(|(_, pick)| !pick.rejects.is_empty()) {
        if pick.keepers.iter().any(|keeper| !unknown.contains(keeper)) {
            rejects.extend_from_slice(&pick.rejects);
        } else {
            left_alone.push(index);
        }
    }
    report.left_alone = left_alone;
    if !rejects.is_empty()
        && let Err(failure) = fill(runner, AlbumKind::Review, date, &rejects, &mut record, &mut report)
    {
        return Err(ApplyError { failure, report });
    }
    Ok(report)
}

fn fill(
    runner: &dyn ScriptRunner,
    kind: AlbumKind,
    date: Date,
    assets: &[AssetId],
    record: &mut impl FnMut(&CreatedAlbum) -> io::Result<()>,
    report: &mut ApplyReport,
) -> Result<(), ApplyFailure> {
    let reply = run(runner, &create_script(kind, date)).map_err(ApplyFailure::Script)?;
    let album = created(&reply, kind, date).ok_or(ApplyFailure::Script(ScriptError::BadReply))?;
    let mut result = AlbumResult {
        album: album.clone(),
        requested: assets.len(),
        added: 0,
        not_found: Vec::new(),
    };
    if let Err(source) = record(&album) {
        let removed = matches!(remove(runner, &album), Ok(Removal::Deleted | Removal::Gone));
        if !removed {
            report.albums.push(result);
        }
        return Err(ApplyFailure::NotRecorded { source, removed });
    }
    let mut outcome = Ok(());
    for (chunk, script) in assets.chunks(CHUNK).zip(add_script(&album.id, assets)) {
        match run(runner, &script).and_then(|reply| unknown(&reply, chunk)) {
            Ok(missing) => {
                result.added += chunk.len() - missing.len();
                result.not_found.extend(missing);
            }
            Err(error) => {
                outcome = Err(ApplyFailure::Script(error));
                break;
            }
        }
    }
    report.albums.push(result);
    outcome
}

/// Reads the reply of the create script.
fn created(reply: &str, kind: AlbumKind, date: Date) -> Option<CreatedAlbum> {
    let (id, name) = reply.split_once('\n')?;
    name.starts_with(&kind.album_name(date)).then_some(())?;
    Some(CreatedAlbum {
        id: AlbumId::try_from(id.to_owned()).ok()?,
        name: name.to_owned(),
        kind,
    })
}

/// Reads the reply of the add script: some of the ids that were sent.
fn unknown(reply: &str, sent: &[AssetId]) -> Result<Vec<AssetId>, ScriptError> {
    reply
        .lines()
        .map(|line| sent.iter().find(|id| id.as_str() == line).cloned())
        .collect::<Option<_>>()
        .ok_or(ScriptError::BadReply)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Removal {
    Deleted,
    Gone,
    Renamed,
}

fn remove(runner: &dyn ScriptRunner, album: &CreatedAlbum) -> Result<Removal, ScriptError> {
    // The script checks the name Photos has now; this checks that the record is one of ours at all.
    if !album.name.starts_with(NAME_PREFIX) {
        return Err(ScriptError::NotOurAlbum);
    }
    match run(runner, &delete_script(&album.id))?.as_str() {
        "deleted" => Ok(Removal::Deleted),
        "gone" => Ok(Removal::Gone),
        "renamed" => Ok(Removal::Renamed),
        _ => Err(ScriptError::BadReply),
    }
}

/// What [`undo`] did with each album it was given.
#[derive(Debug, Default)]
pub struct UndoReport {
    pub deleted: Vec<CreatedAlbum>,
    /// Not in the library Photos has open: deleted already, or Photos has another library open.
    pub gone: Vec<CreatedAlbum>,
    /// Left alone, because the user has renamed it.
    pub renamed: Vec<CreatedAlbum>,
    /// Still there; running [`undo`] again retries them.
    pub failed: Vec<(CreatedAlbum, ScriptError)>,
}

/// Removes albums that [`apply`] created. The photos in them stay in the library.
pub fn undo(runner: &dyn ScriptRunner, albums: &[CreatedAlbum]) -> UndoReport {
    let mut report = UndoReport::default();
    for album in albums {
        match remove(runner, album) {
            Ok(Removal::Deleted) => report.deleted.push(album.clone()),
            Ok(Removal::Gone) => report.gone.push(album.clone()),
            Ok(Removal::Renamed) => report.renamed.push(album.clone()),
            Err(error) => report.failed.push((album.clone(), error)),
        }
    }
    report
}

/// Removes those albums of `report` that [`AlbumResult::nothing_found`] says got nothing. Albums that received
/// photos, or whose chunks did not all succeed, are left for [`undo`].
pub fn remove_empty(runner: &dyn ScriptRunner, report: &ApplyReport) -> UndoReport {
    let empty: Vec<_> = report
        .albums
        .iter()
        .filter(|result| result.nothing_found())
        .map(|result| result.album.clone())
        .collect();
    undo(runner, &empty)
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::path::Path;

    use super::*;

    const SOURCES: [(&str, &str); 3] = [
        ("add_items.applescript", ADD),
        ("create_album.applescript", CREATE),
        ("delete_album.applescript", DELETE),
    ];

    /// The code without comments, lower case.
    fn code(source: &str) -> Vec<String> {
        source
            .lines()
            .map(|line| line.trim().to_lowercase())
            .filter(|line| !line.starts_with("--"))
            .collect()
    }

    #[test]
    fn every_script_file_is_checked_here() {
        let folder = Path::new(env!("CARGO_MANIFEST_DIR")).join("src/photos_albums/scripts");
        let mut files: Vec<_> = fs::read_dir(folder)
            .unwrap()
            .map(|entry| entry.unwrap().file_name().into_string().unwrap())
            .collect();
        files.sort();
        assert_eq!(files, SOURCES.map(|(name, _)| name));
    }

    #[test]
    fn no_script_can_delete_a_media_item() {
        for (name, source) in SOURCES {
            assert!(source.is_ascii(), "{name}: osascript may misread anything else");
            let code = code(source);
            for line in &code {
                for banned in [
                    "remove",
                    "erase",
                    "trash",
                    "move ",
                    "duplicate",
                    "import",
                    "export",
                    "do shell",
                    "run script",
                    "system events",
                    "finder",
                    "recently deleted",
                ] {
                    assert!(!line.contains(banned), "{name}: {line}");
                }
            }
            // The quoted reply "deleted" is not the verb.
            let deletes: Vec<_> = code
                .iter()
                .filter(|line| line.replace("\"deleted\"", "").contains("delete"))
                .collect();
            if source == DELETE {
                assert_eq!(deletes, ["delete thealbum"]);
                assert!(!code.iter().any(|line| line.contains("media item")));
                let targets: Vec<_> = code.iter().filter(|line| line.starts_with("set thealbum ")).collect();
                assert_eq!(targets, ["set thealbum to album id albumid"]);
                // The name is checked between finding the album and removing it.
                let at = |wanted: &str| code.iter().position(|line| line.starts_with(wanted)).unwrap();
                assert!(at("set thealbum ") < at("if albumname does not start with requiredprefix then return"));
                assert!(at("if albumname does not start with requiredprefix then return") < at("delete thealbum"));
            } else {
                assert!(deletes.is_empty(), "{name}: {deletes:?}");
            }
        }
    }

    #[test]
    fn the_scripts_check_the_same_prefix() {
        assert_eq!(NAME_PREFIX, format!("BurstHunter {} ", char::from_u32(8211).unwrap()));
        for source in [ADD, DELETE] {
            assert!(source.contains("set requiredPrefix to \"BurstHunter \" & (character id 8211) & \" \""));
        }
    }

    #[test]
    fn every_script_gives_photos_the_same_time_per_event() {
        let wanted = format!("with timeout of {} seconds", EVENT_TIMEOUT.as_secs());
        for (name, source) in SOURCES {
            assert!(source.contains(&wanted), "{name}");
        }
    }

    #[test]
    fn error_numbers_are_read_from_what_osascript_prints() {
        let printed = "18:43: execution error: Not authorized to send Apple events to Photos. (-1743)\n";
        assert_eq!(error_number(printed), Some(-1743));
        assert_eq!(error_number("execution error: a (b) c (9001)"), Some(9001));
        assert_eq!(error_number("syntax error"), None);
    }
}
