//! The full picture, and how any image is sent.

use laravel::http::Streamed;
use laravel::prelude::*;
use tokio::io::AsyncReadExt;

use crate::actions::images::{self, Image};
use crate::models::{Library, Photo};

const CHUNK: usize = 64 * 1024;

pub async fn show(photo: Photo, request: Request) -> laravel::Result<Response> {
    let library = library_of(&photo).await?;
    let image = images::full(photo, library).await?.or_abort(404)?;

    Ok(send(image, &request))
}

pub(super) async fn library_of(photo: &Photo) -> laravel::Result<Library> {
    Library::find(photo.library_id).await?.or_abort(404)
}

/// Streams the open file. The browser keeps it to itself and asks each time whether it has changed.
pub(super) fn send(image: Image, request: &Request) -> Response {
    let version = format!("\"{}\"", image.version);
    let headers = [
        ("cache-control", "private, no-cache"),
        ("etag", version.as_str()),
        ("x-content-type-options", "nosniff"),
        // No other site may put the user's photos on its pages.
        ("cross-origin-resource-policy", "same-origin"),
    ];
    if request.header("if-none-match") == Some(version.as_str()) {
        return StatusCode::NOT_MODIFIED.into_response().with_headers(headers);
    }
    let mut file = tokio::fs::File::from_std(image.file);

    Streamed::channel(async move |sender| {
        loop {
            let mut chunk = Vec::with_capacity(CHUNK);
            if (&mut file).take(CHUNK as u64).read_to_end(&mut chunk).await? == 0 {
                return Ok(());
            }
            sender.send(chunk).await?;
        }
    })
    .content_type(image.content_type)
    .into_response()
    .with_headers(headers)
}
