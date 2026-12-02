use laravel::inertia;
use laravel::prelude::*;

use crate::actions::scanning;
use crate::models::Library;

/// Only queues the scan.
pub async fn store(mut library: Library) -> laravel::Result<Redirect> {
    if !scanning::start_scan(&mut library).await? {
        inertia::flash("toast", "This library is already being worked on.")?;
    }

    Ok(Redirect::back())
}
