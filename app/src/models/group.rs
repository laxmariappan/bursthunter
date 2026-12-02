use bursthunter_engine::group as engine;
use laravel::db::Condition;
use laravel::model::{BelongsTo, Faker, HasMany, IntoCreate, create, factory, model};
use laravel::prelude::*;
use laravel::time::Timestamp;
use serde::{Deserialize, Serialize};

use crate::models::{Library, Photo};

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize, Enum)]
#[serde(rename_all = "snake_case")]
pub enum GroupKind {
    Burst,
    Duplicate,
}

impl From<engine::GroupKind> for GroupKind {
    fn from(kind: engine::GroupKind) -> Self {
        match kind {
            engine::GroupKind::Burst => Self::Burst,
            engine::GroupKind::Duplicate => Self::Duplicate,
        }
    }
}

#[model]
pub struct Group {
    pub id: i64,
    pub library_id: i64,
    pub kind: GroupKind,
    pub best_photo_id: Option<i64>,
    /// Number of photos in the group.
    pub size: u32,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,

    #[belongs_to]
    pub library: BelongsTo<Library>,
    #[belongs_to]
    pub best_photo: BelongsTo<Option<Photo>>,
    #[has_many]
    pub photos: HasMany<Photo>,
}

impl Group {
    /// Has something to choose between: moved photos may have left a group with one.
    pub fn reviewable() -> Condition {
        Group::photos.count_where(Photo::moved_batch_id.is_null()).ge(2)
    }
}

#[factory(Group)]
pub struct GroupFactory;

impl GroupFactory {
    fn definition(_fake: &mut Faker) -> impl IntoCreate<Group> {
        create!(Group {
            library: Library::factory(),
            kind: GroupKind::Burst,
            size: 2_u32,
        })
    }
}
