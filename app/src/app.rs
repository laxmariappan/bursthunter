use laravel::foundation::ApplicationBuilder;
use laravel::http::middleware::TrustHosts;
use laravel::{Application, inertia};

use crate::config::database::DATA_DIR;
use crate::http::middleware::{HandleInertiaRequests, ensure_loopback_host};
use crate::routes;

pub fn configure() -> ApplicationBuilder {
    Application::configure()
        .with_migrations(laravel::db::migrations!("database/migrations"))
        .with_schema(laravel::db::schema!("database/schema"))
        .with_routing(|routing, _| {
            // No health check: the framework answers it before any middleware, the host check included.
            routing.web(routes::web::routes);
        })
        .with_middleware(|middleware, _| {
            // `ensure_loopback_host` is stricter than `TrustHosts`, which would also reject `localhost`
            // in production because `APP_URL` names 127.0.0.1.
            middleware.remove::<TrustHosts>().prepend(ensure_loopback_host);
            middleware.web(|web| {
                web.append(inertia::middleware(HandleInertiaRequests));
            });
        })
        .booted(|app| async move {
            // SQLite creates the database file but not its parent directory...
            tokio::fs::create_dir_all(app.config().app.base_path.join(DATA_DIR)).await?;

            laravel::Result::Ok(())
        })
}

pub fn create() -> Application {
    configure().create()
}
