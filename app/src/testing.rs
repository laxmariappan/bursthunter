use std::sync::atomic::{AtomicU32, Ordering};

use laravel::Application;
use laravel::foundation::ApplicationBuilder;

/// Create a fresh application for tests, reading `.env.testing` or `.env` with the overrides below.
pub fn create() -> Application {
    configure().create()
}

pub fn configure() -> ApplicationBuilder {
    // A data directory per application: test databases run side by side and reuse ids, and so lock files.
    static APPLICATIONS: AtomicU32 = AtomicU32::new(0);
    let data = format!(
        "storage/app/.bursthunter-data/{}-{}",
        std::process::id(),
        APPLICATIONS.fetch_add(1, Ordering::Relaxed)
    );

    crate::configure()
        .for_testing(env!("CARGO_MANIFEST_DIR"))
        .with_envs([
            ("APP_ENV", "testing"),
            ("APP_DEBUG", "true"),
            ("BCRYPT_ROUNDS", "4"),
            ("BROADCAST_CONNECTION", "discard"),
            // Never the real Photos app. A test of albums swaps in a fake runner.
            ("BURSTHUNTER_PHOTOS_AUTOMATION", "false"),
            // Never the real data directory, whatever the build or the shell says...
            ("BURSTHUNTER_DATA_DIR", data.as_str()),
            ("CACHE_STORE", "memory"),
            // Keeps test database copies away from the real data directory...
            ("DATABASE_URL", "sqlite://storage/app/testing.sqlite?mode=rwc"),
            ("DB_CONNECTION", "sqlite"),
            ("FEATURE_STORE", "memory"),
            ("INERTIA_SSR", "false"),
            ("MAIL_MAILER", "log"),
            ("OTEL_SDK_DISABLED", "true"),
            ("QUEUE_CONNECTION", "sync"),
            ("SEARCH_ENGINE", "database"),
            ("SESSION_DRIVER", "memory"),
            ("SMS_SENDER", "log"),
            ("WORKFLOW_STORE", "memory"),
        ])
        .refresh_database()
}
