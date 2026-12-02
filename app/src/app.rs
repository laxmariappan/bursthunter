use bursthunter_engine::photos_source;
use laravel::foundation::ApplicationBuilder;
use laravel::http::middleware::TrustHosts;
use laravel::{Application, inertia, task};

use crate::config::data::{self, DataDir, DataDirError};
use crate::http::middleware::{HandleInertiaRequests, ensure_loopback_host};
use crate::{release, routes};

pub fn configure() -> ApplicationBuilder {
    let application = Application::configure()
        .with_config(data::apply)
        .with_migrations(laravel::db::migrations!("database/migrations"))
        .with_schema(laravel::db::schema!("database/schema"))
        .with_routing(|routing, _| {
            // No health check: the framework answers it before any middleware, the host check included.
            // Images are outside the `web` group: no session is read or written for each of them.
            routing.web(routes::web::routes).routes(routes::images::routes);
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
            let config = app.config();
            let data = config.section::<DataDir>();
            data.prepare()?;
            if config.app.key.is_none() {
                data.app_key(config.app.cipher)?;
                return Err(DataDirError::KeyNotLoaded.into());
            }

            // A killed process can leave a copy of the Photos database behind.
            let cache = data.photos_db_cache();
            if let Err(error) = task::spawn_blocking(move || photos_source::sweep(&cache)).await? {
                tracing::warn!(%error, "could not remove old copies of the Photos database");
            }

            laravel::Result::Ok(())
        });

    if cfg!(debug_assertions) {
        application
    } else {
        application.replace_env(release::process_environment())
    }
}

pub fn create() -> Application {
    configure().create()
}
