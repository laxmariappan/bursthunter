use laravel::prelude::*;

use crate::actions::images;
use crate::http::handlers::photo_files::{library_of, send};
use crate::models::Photo;

pub async fn show(photo: Photo, request: Request) -> laravel::Result<Response> {
    let library = library_of(&photo).await?;
    let image = images::thumbnail(photo, library).await?.or_abort(404)?;

    Ok(send(image, &request))
}
