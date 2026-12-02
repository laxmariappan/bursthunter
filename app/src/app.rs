use laravel::foundation::ApplicationBuilder;
use laravel::{Application, inertia, model};

use crate::config::database::DATA_DIR;
use crate::http::middleware::{HandleInertiaRequests, example_middleware};
use crate::models::User;
use crate::routes;

pub fn configure() -> ApplicationBuilder {
    Application::configure()
        .with_migrations(laravel::db::migrations!("database/migrations"))
        .with_schema(laravel::db::schema!("database/schema"))
        .with_auth(|auth, _| {
            auth.session::<model::Users<User>>();
        })
        .with_routing(|routing, _| {
            routing
                .web(routes::web::routes)
                .api(routes::api::routes)
                .channels(routes::channels::routes)
                .health("/up");
        })
        .with_middleware(|middleware, _| {
            middleware.web(|web| {
                web.append(inertia::middleware(HandleInertiaRequests))
                    .append(example_middleware);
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
