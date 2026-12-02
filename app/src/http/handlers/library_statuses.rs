use laravel::prelude::*;

use crate::http::handlers::libraries::LibraryProgress;
use crate::models::Library;

pub async fn show(library: Library) -> laravel::Result<Json<LibraryProgress>> {
    Ok(Json(LibraryProgress::of(&library).await?))
}
