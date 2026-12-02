//! Finds out what the copied database looks like and reads its asset rows. See "Photos schema" in
//! `docs/DECISIONS.md`.

use std::path::Path;

use rusqlite::types::ValueRef;
use rusqlite::{Connection, OpenFlags, Row};

use super::{Asset, PhotosError};

/// Seconds from the Unix epoch to 2001-01-01T00:00:00Z, where Core Data dates start.
pub(crate) const CORE_DATA_EPOCH_SECS: i64 = 978_307_200;

const KIND_PHOTO: i64 = 0;

/// In the order of the `SELECT`; the trashed flag comes last because it is only filtered on.
const COLUMNS: [&str; 10] = [
    "ZUUID",
    "ZDIRECTORY",
    "ZFILENAME",
    "ZDATECREATED",
    "ZMODIFICATIONDATE",
    "ZWIDTH",
    "ZHEIGHT",
    "ZHIDDEN",
    "ZKIND",
    "ZTRASHEDSTATE",
];

/// The table that lists the assets, which depends on the version of Photos.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AssetTable {
    /// `ZASSET`: Photos 6 (macOS 11) and later.
    Asset,
    /// `ZGENERICASSET`: Photos 5 (macOS 10.15).
    GenericAsset,
}

impl AssetTable {
    pub fn name(self) -> &'static str {
        match self {
            Self::Asset => "ZASSET",
            Self::GenericAsset => "ZGENERICASSET",
        }
    }
}

pub(super) struct Rows {
    pub table: AssetTable,
    /// Without files.
    pub assets: Vec<Asset>,
    pub skipped_non_images: usize,
    pub unusable: usize,
}

pub(super) fn read(database: &Path) -> Result<Rows, PhotosError> {
    let connection = Connection::open_with_flags(
        database,
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )?;
    let table = detect(&connection)?;

    // Only fixed names are put into the statement.
    let sql = format!(
        "SELECT {} FROM {} WHERE IFNULL(ZTRASHEDSTATE, 0) = 0",
        COLUMNS[..COLUMNS.len() - 1].join(", "),
        table.name()
    );
    let mut statement = connection.prepare(&sql)?;
    let mut query = statement.query([])?;
    let mut rows = Rows {
        table,
        assets: Vec::new(),
        skipped_non_images: 0,
        unusable: 0,
    };
    while let Some(row) = query.next()? {
        if integer(row, 8)? != Some(KIND_PHOTO) {
            rows.skipped_non_images += 1;
            continue;
        }
        match text(row, 0)?.filter(|uuid| is_uuid(uuid)) {
            Some(uuid) => rows.assets.push(Asset {
                uuid,
                directory: text(row, 1)?.unwrap_or_default(),
                filename: text(row, 2)?.unwrap_or_default(),
                captured_at_ms: date(row, 3)?,
                modified_at_ms: date(row, 4)?,
                width: dimension(row, 5)?,
                height: dimension(row, 6)?,
                hidden: integer(row, 7)?.is_some_and(|flag| flag != 0),
                file: None,
            }),
            None => rows.unusable += 1,
        }
    }
    Ok(rows)
}

fn detect(connection: &Connection) -> Result<AssetTable, PhotosError> {
    let mut statement = connection.prepare("SELECT name FROM pragma_table_info(?1)")?;
    for table in [AssetTable::Asset, AssetTable::GenericAsset] {
        let present = statement
            .query_map([table.name()], |row| row.get::<_, String>(0))?
            .collect::<Result<Vec<_>, _>>()?;
        if present.is_empty() {
            continue;
        }
        let missing: Vec<_> = COLUMNS
            .into_iter()
            .filter(|wanted| !present.iter().any(|name| name.eq_ignore_ascii_case(wanted)))
            .collect();
        return if missing.is_empty() {
            Ok(table)
        } else {
            Err(PhotosError::MissingColumns {
                table: table.name(),
                columns: missing,
            })
        };
    }
    Err(PhotosError::NoAssetTable)
}

/// Whether `text` has the 8-4-4-4-12 hexadecimal form. UUIDs end up in file name matches and in scripts.
pub(crate) fn is_uuid(text: &str) -> bool {
    text.len() == 36
        && text.bytes().enumerate().all(|(at, byte)| match at {
            8 | 13 | 18 | 23 => byte == b'-',
            _ => byte.is_ascii_hexdigit(),
        })
}

// SQLite columns hold any type, so a surprising value counts as missing instead of failing the whole library.

fn text(row: &Row<'_>, column: usize) -> rusqlite::Result<Option<String>> {
    Ok(match row.get_ref(column)? {
        ValueRef::Text(bytes) => std::str::from_utf8(bytes).ok().map(str::to_owned),
        _ => None,
    })
}

fn integer(row: &Row<'_>, column: usize) -> rusqlite::Result<Option<i64>> {
    Ok(match row.get_ref(column)? {
        ValueRef::Integer(number) => Some(number),
        _ => None,
    })
}

fn dimension(row: &Row<'_>, column: usize) -> rusqlite::Result<u32> {
    Ok(integer(row, column)?
        .and_then(|number| u32::try_from(number).ok())
        .unwrap_or(0))
}

/// A Core Data date (seconds since 2001) as milliseconds since the Unix epoch.
fn date(row: &Row<'_>, column: usize) -> rusqlite::Result<Option<i64>> {
    let seconds = match row.get_ref(column)? {
        ValueRef::Real(seconds) => seconds,
        ValueRef::Integer(seconds) => seconds as f64,
        _ => return Ok(None),
    };
    let millis = ((seconds + CORE_DATA_EPOCH_SECS as f64) * 1000.0).round();
    // Far beyond any real date, and exactly representable.
    Ok((millis.abs() < 1e15).then_some(millis as i64))
}
