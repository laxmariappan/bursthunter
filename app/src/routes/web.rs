use laravel::prelude::*;

use crate::http::handlers::{
    batch_undos, batches, group_decisions, home, libraries, library_batches, library_reviews, library_scans,
    library_settings, library_statuses, photo_decisions,
};

pub fn routes(route: &mut Router) {
    route.get("/", home::index);
    route.post("/libraries", libraries::store);
    route.post("/libraries/{library}/scan", library_scans::store);
    route.get("/libraries/{library}/status", library_statuses::show);
    route.get("/libraries/{library}/review", library_reviews::show);
    route.patch("/libraries/{library}/settings", library_settings::update);
    route.post("/photos/{photo}/decision", photo_decisions::store);
    route.post("/groups/{group}/decision", group_decisions::store);
    route.post("/libraries/{library}/apply", library_batches::store);
    route.post("/batches/{batch}/undo", batch_undos::store);
    route.delete("/batches/{batch}", batches::destroy);

    route.fallback(async || laravel::abort(404));
}
