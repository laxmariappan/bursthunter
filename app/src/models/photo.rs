use bursthunter_engine::analyze::Analysis;
use bursthunter_engine::scan::FileStamp;
use bursthunter_engine::source::{AssetStamp, ChangeStamp, Item};
use bursthunter_engine::{group, meta, photos_source};
use laravel::model::{BelongsTo, Faker, Fill, IntoCreate, create, factory, model};
use laravel::prelude::*;
use laravel::time::Timestamp;
use serde::{Deserialize, Serialize};

use crate::models::{Batch, Group, Library};

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize, Enum)]
#[serde(rename_all = "snake_case")]
pub enum FileKind {
    Original,
    /// A smaller rendition standing in for an Apple Photos original.
    Derivative,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize, Enum)]
#[serde(rename_all = "snake_case")]
pub enum TimeSource {
    Exif,
    Mtime,
    Asset,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize, Enum)]
#[serde(rename_all = "snake_case")]
pub enum Decision {
    /// Not in a group.
    None,
    Keep,
    Reject,
}

#[model]
pub struct Photo {
    pub id: i64,
    pub library_id: i64,
    /// Identifies the photo across re-scans: the relative path in a folder, the asset UUID in Apple Photos.
    pub source_key: String,
    pub asset_uuid: Option<String>,
    pub asset_modified_at_ms: Option<i64>,
    #[default]
    pub file_kind: FileKind,
    /// The file that was analysed, relative to the library.
    pub rel_path: String,
    pub size_bytes: u64,
    /// Nanoseconds since the Unix epoch.
    pub mtime_nanos: i64,
    /// Milliseconds since the Unix epoch.
    pub captured_at_ms: i64,
    pub time_source: TimeSource,
    /// As displayed, orientation applied.
    pub width: u32,
    pub height: u32,
    pub content_hash: String,
    pub phash: String,
    #[serde(skip_serializing)]
    pub signature: String,
    pub sharpness: f64,
    pub exposure_penalty: f64,
    /// 0 to 100 within the group; `None` outside one.
    pub score: Option<f64>,
    pub group_id: Option<i64>,
    #[default]
    pub decision: Decision,
    pub moved_batch_id: Option<i64>,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,

    #[belongs_to]
    pub library: BelongsTo<Library>,
    #[belongs_to]
    pub group: BelongsTo<Option<Group>>,
    #[belongs_to]
    pub moved_batch: BelongsTo<Option<Batch>>,
}

impl Photo {
    /// What a re-scan compares with, to skip unchanged photos.
    pub fn change_stamp(&self) -> ChangeStamp {
        ChangeStamp {
            rel_path: self.rel_path.clone().into(),
            file: self.file_stamp(),
            asset: self.asset_uuid.clone().map(|uuid| AssetStamp {
                uuid,
                modified_at_ms: self.asset_modified_at_ms,
                // The asset's date, when it has one, is the capture time.
                captured_at_ms: (self.time_source == TimeSource::Asset).then_some(self.captured_at_ms),
            }),
        }
    }

    /// The stored measurements, enough to regroup or apply without analysing the file again.
    pub fn analysis(&self) -> laravel::Result<Analysis> {
        Ok(Analysis {
            stamp: self.file_stamp(),
            content_hash: self.content_hash.parse()?,
            captured_at_ms: self.captured_at_ms,
            time_source: self.time_source.into(),
            width: self.width,
            height: self.height,
            phash: self.phash.parse()?,
            signature: self.signature.parse()?,
            sharpness: self.sharpness,
            exposure_penalty: self.exposure_penalty,
        })
    }

    fn file_stamp(&self) -> FileStamp {
        FileStamp {
            size: self.size_bytes,
            mtime_nanos: self.mtime_nanos,
        }
    }
}

/// The columns a scan writes. Group, score, decision and batch are left to grouping, review and apply.
#[derive(Fill)]
#[fills(Photo)]
pub struct ScannedPhoto {
    pub source_key: String,
    pub asset_uuid: Option<String>,
    pub asset_modified_at_ms: Option<i64>,
    pub file_kind: FileKind,
    pub rel_path: String,
    pub size_bytes: u64,
    pub mtime_nanos: i64,
    pub captured_at_ms: i64,
    pub time_source: TimeSource,
    pub width: u32,
    pub height: u32,
    pub content_hash: String,
    pub phash: String,
    pub signature: String,
    pub sharpness: f64,
    pub exposure_penalty: f64,
}

impl ScannedPhoto {
    pub fn new(item: &Item, analysis: &Analysis) -> laravel::Result<Self> {
        let rel_path = item
            .rel_path
            .to_str()
            .ok_or_else(|| laravel::Error::msg("a photo's path is not UTF-8"))?;

        Ok(Self {
            source_key: item.key.clone(),
            asset_uuid: item.asset_uuid.clone(),
            asset_modified_at_ms: item.stamp.asset.as_ref().and_then(|asset| asset.modified_at_ms),
            file_kind: item.kind.into(),
            rel_path: rel_path.to_owned(),
            size_bytes: analysis.stamp.size,
            mtime_nanos: analysis.stamp.mtime_nanos,
            captured_at_ms: analysis.captured_at_ms,
            time_source: analysis.time_source.into(),
            width: analysis.width,
            height: analysis.height,
            content_hash: analysis.content_hash.to_string(),
            phash: analysis.phash.to_string(),
            signature: analysis.signature.to_string(),
            sharpness: analysis.sharpness,
            exposure_penalty: analysis.exposure_penalty,
        })
    }
}

impl From<photos_source::FileKind> for FileKind {
    fn from(kind: photos_source::FileKind) -> Self {
        match kind {
            photos_source::FileKind::Original => Self::Original,
            photos_source::FileKind::Derivative => Self::Derivative,
        }
    }
}

impl From<meta::TimeSource> for TimeSource {
    fn from(source: meta::TimeSource) -> Self {
        match source {
            meta::TimeSource::Exif => Self::Exif,
            meta::TimeSource::Mtime => Self::Mtime,
            meta::TimeSource::Asset => Self::Asset,
        }
    }
}

impl From<TimeSource> for meta::TimeSource {
    fn from(source: TimeSource) -> Self {
        match source {
            TimeSource::Exif => Self::Exif,
            TimeSource::Mtime => Self::Mtime,
            TimeSource::Asset => Self::Asset,
        }
    }
}

impl From<group::Decision> for Decision {
    fn from(decision: group::Decision) -> Self {
        match decision {
            group::Decision::Keep => Self::Keep,
            group::Decision::Reject => Self::Reject,
        }
    }
}

#[factory(Photo)]
pub struct PhotoFactory;

impl PhotoFactory {
    fn definition(fake: &mut Faker) -> impl IntoCreate<Photo> {
        let name = format!("{}.jpg", fake.uuid());

        create!(Photo {
            library: Library::factory(),
            source_key: name.clone(),
            rel_path: name,
            size_bytes: 1_000_u64,
            mtime_nanos: 1_700_000_000_000_000_000_i64,
            captured_at_ms: 1_700_000_000_000_i64,
            time_source: TimeSource::Exif,
            width: 960_u32,
            height: 720_u32,
            content_hash: "0".repeat(64),
            phash: "0".repeat(16),
            signature: "0".repeat(2048),
            sharpness: 100.0,
            exposure_penalty: 0.0,
        })
    }
}
