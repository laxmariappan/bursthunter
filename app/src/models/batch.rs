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

#[model]
pub struct Batch {
    pub id: i64,
    pub library_id: i64,
    #[default]
    pub status: BatchStatus,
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
    pub error: Option<String>,
    pub undone_at: Option<Timestamp>,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,

    #[belongs_to]
    pub library: BelongsTo<Library>,
    #[has_many(foreign_key = "moved_batch_id")]
    pub photos: HasMany<Photo>,
}

impl Batch {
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
