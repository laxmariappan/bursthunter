use bursthunter_engine::group::Settings;
use laravel::model::{Faker, HasMany, IntoCreate, create, factory, model};
use laravel::prelude::*;
use laravel::time::Timestamp;
use serde::{Deserialize, Serialize};

use crate::models::{Batch, Group, Photo};

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize, Enum)]
#[serde(rename_all = "snake_case")]
pub enum LibraryKind {
    Folder,
    ApplePhotos,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize, Enum)]
#[serde(rename_all = "snake_case")]
pub enum LibraryStatus {
    Idle,
    Scanning,
    Grouping,
    /// Rejects are queued to be moved, or put in albums, or that is being done.
    Applying,
    Undoing,
    Ready,
    Error,
}

impl LibraryStatus {
    pub const BUSY: [Self; 4] = [Self::Scanning, Self::Grouping, Self::Applying, Self::Undoing];

    /// Whether any work on the library is queued or running.
    pub fn is_busy(self) -> bool {
        Self::BUSY.contains(&self)
    }

    /// An apply or undo is queued or running: decisions are closed until it ends.
    pub fn changes_files(self) -> bool {
        matches!(self, Self::Applying | Self::Undoing)
    }
}

/// Why the last scan or regroup failed.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize, Enum)]
#[serde(rename_all = "snake_case")]
pub enum LibraryError {
    /// For Apple Photos, usually missing Full Disk Access.
    PermissionDenied,
    NotFound,
    Unsupported,
    /// Try again later.
    Busy,
    Failed,
}

#[model]
pub struct Library {
    pub id: i64,
    pub kind: LibraryKind,
    /// Canonical.
    pub path: String,
    pub name: String,
    #[default]
    pub burst_gap_secs: u32,
    #[default]
    pub similar_threshold: u32,
    #[default]
    pub status: LibraryStatus,
    #[default]
    pub progress_done: u64,
    #[default]
    pub progress_total: u64,
    /// Apple Photos assets with neither an original nor a rendition on this machine.
    #[default]
    pub not_downloaded_count: u64,
    /// Hidden Apple Photos assets, which are left alone.
    #[default]
    pub hidden_count: u64,
    /// HEIC photos that could not be converted.
    #[default]
    pub unsupported_count: u64,
    /// Entries or photos that could not be read.
    #[default]
    pub problem_count: u64,
    /// A message for the user.
    pub error: Option<String>,
    pub error_kind: Option<LibraryError>,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,

    #[has_many]
    pub photos: HasMany<Photo>,
    #[has_many]
    pub groups: HasMany<Group>,
    #[has_many]
    pub batches: HasMany<Batch>,
}

impl Library {
    pub fn grouping_settings(&self) -> Settings {
        Settings {
            burst_gap_secs: self.burst_gap_secs,
            similar_threshold: self.similar_threshold,
            ..Settings::default()
        }
    }
}

#[factory(Library)]
pub struct LibraryFactory;

impl LibraryFactory {
    fn definition(fake: &mut Faker) -> impl IntoCreate<Library> {
        create!(Library {
            kind: LibraryKind::Folder,
            path: format!("/nonexistent/bursthunter/{}", fake.uuid()),
            name: fake.word(),
        })
    }

    pub fn apple_photos(self) -> Self {
        self.state(|library, fake| {
            library
                .kind(LibraryKind::ApplePhotos)
                .path(format!("/nonexistent/bursthunter/{}.photoslibrary", fake.uuid()))
        })
    }
}
