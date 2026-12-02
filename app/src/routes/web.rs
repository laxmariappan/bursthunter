use laravel::prelude::*;

use crate::http::handlers::{
    group_decisions, home, libraries, library_reviews, library_scans, library_settings, library_statuses,
    photo_decisions,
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

    route.fallback(async || laravel::abort(404));
}
