use bursthunter_engine::photos_albums::CreatedAlbum;
use laravel::db::Json;
use laravel::model::{BelongsTo, Faker, HasMany, IntoCreate, create, factory, model, update};
use laravel::prelude::*;
use laravel::time::Timestamp;
use serde::{Deserialize, Serialize};

use crate::models::{Library, Photo};

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize, Enum)]
#[serde(rename_all = "snake_case")]
pub enum BatchStatus {
    /// Recorded before anything is moved or added: a batch still in this state was cut short.
    Applying,
    Applied,
    /// Apply or undo did only part of its work. The batch can still be undone.
    Partial,
    Undone,
}

/// Why the last apply or undo of a batch did not do all of its work.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize, Enum)]
#[serde(rename_all = "snake_case")]
pub enum BatchError {
    /// Apply was cut short after it had started.
    Interrupted,
    /// Apply never got to move anything.
    Cancelled,
    /// Some photos could not be moved.
    FilesFailed,
    /// Undo moved nothing, because files are in the way.
    Conflicts,
    LibraryNotFound,
    /// Apple Photos: macOS does not let BurstHunter control Photos (PRD P5).
    NotAuthorized,
    NotResponding,
    /// Photos knew none of the photos: it probably has another library open.
    NothingFound,
    PartlyFound,
    /// Undo did not find the albums in the library Photos has open.
    AlbumsGone,
    Failed,
}

/// A photo that apply or undo could not deal with.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Problem {
    /// Relative to the library.
    pub path: String,
    pub reason: String,
}

#[model]
pub struct Batch {
    pub id: i64,
    pub library_id: i64,
    #[default]
    pub status: BatchStatus,
    /// Of the rejects the user confirmed. Apply moves nothing if they are no longer these.
    pub rejects_fingerprint: Option<String>,
    /// Its result is no longer news: a newer batch has been forgotten since.
    #[default]
    pub dismissed: bool,
    /// Folder libraries only.
    pub manifest_path: Option<String>,
    /// Apple Photos libraries only: the albums BurstHunter created.
    #[default]
    pub albums: Json<Vec<CreatedAlbum>>,
    /// Photos moved or, in Apple Photos, added to the review album.
    #[default]
    pub files_moved: u64,
    #[default]
    pub bytes_moved: u64,
    #[default]
    pub files_failed: u64,
    /// Groups apply left alone, so that it never takes every photo of one.
    #[default]
    pub groups_skipped: u64,
    /// A message for the user.
    pub error: Option<String>,
    pub error_kind: Option<BatchError>,
    /// The first of the photos that failed.
    #[default]
    pub problems: Json<Vec<Problem>>,
    pub undone_at: Option<Timestamp>,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,

    #[belongs_to]
    pub library: BelongsTo<Library>,
    #[has_many(foreign_key = "moved_batch_id")]
    pub photos: HasMany<Photo>,
}

impl Batch {
    /// Whether it left anything to take back. An apply that moved and made nothing did not.
    pub fn is_undoable(&self) -> bool {
        self.status != BatchStatus::Undone && (self.manifest_path.is_some() || !self.albums.0.is_empty())
    }

    /// Call before adding anything to `album`, so that undo can always find it.
    pub async fn record_album(&mut self, album: CreatedAlbum) -> laravel::Result<()> {
        let mut albums = self.albums.clone();
        albums.0.push(album);

        update!(self { albums }).await?;

        Ok(())
    }
}

#[factory(Batch)]
pub struct BatchFactory;

impl BatchFactory {
    fn definition(_fake: &mut Faker) -> impl IntoCreate<Batch> {
        create!(Batch {
            library: Library::factory(),
        })
    }
}
