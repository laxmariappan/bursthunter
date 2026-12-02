use laravel::config::Section;
use laravel::inertia::{self, Page, props};

use crate::config::photos::PhotosDefaults;
use crate::http::handlers::libraries::LibrarySummary;
use crate::models::Library;

pub async fn index(photos: Section<PhotosDefaults>) -> laravel::Result<Page> {
    let recent = Library::query()
        .order_by(Library::updated_at.desc())
        .order_by(Library::id.desc())
        .get()
        .await?;
    let mut libraries = Vec::with_capacity(recent.len());
    for library in recent {
        libraries.push(LibrarySummary::of(library).await?);
    }

    Ok(inertia::render(
        "Home",
        props! { libraries, default_photos_path => photos.library_path() },
    ))
}
