use laravel::prelude::*;

use crate::http::handlers::{photo_files, photo_thumbnails};

pub fn routes(route: &mut Router) {
    route.get("/photos/{photo}/thumb", photo_thumbnails::show);
    route.get("/photos/{photo}/full", photo_files::show);
}
