use laravel::config;
use laravel::config::cors::{Allowed, Cors};

// The framework's default lets any origin call `api/*`, so this says "none" explicitly.
#[config::section]
fn cors() -> Cors {
    Cors {
        paths: Vec::new(),
        origins: Allowed::Only(Vec::new()),
        ..Cors::default()
    }
}
