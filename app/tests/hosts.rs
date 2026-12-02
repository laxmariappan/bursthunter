use laravel::testing::prelude::*;

// `TrustHosts` only ever checked hosts here, and it refused `localhost`. `refresh_database` refuses
// to run in production, so this builds on `configure` without it.
fn in_production() -> Application {
    app::configure()
        .for_testing(env!("CARGO_MANIFEST_DIR"))
        .with_env("APP_ENV", "production")
        .create()
}

#[laravel::test]
async fn loopback_hosts_are_served(app: Application) {
    for host in ["127.0.0.1", "127.0.0.1:8000", "localhost:8000", "[::1]:8000"] {
        app.get("/").header("host", host).await.assert_ok();
    }
}

#[laravel::test]
async fn other_hosts_are_rejected_on_every_path(app: Application) {
    for host in ["", "evil.example", "127.0.0.1.evil.example", "localhost.evil.com"] {
        for path in ["/", "/up", "/favicon.ico", "/missing"] {
            app.get(path).header("host", host).await.assert_status(400);
        }
    }
}

#[laravel::test]
async fn a_forwarded_host_does_not_stand_in_for_the_host(app: Application) {
    app.get("/")
        .header("host", "evil.example")
        .header("x-forwarded-host", "127.0.0.1")
        .await
        .assert_status(400);
}

#[laravel::test(app = in_production)]
async fn localhost_is_served_in_production_too(app: Application) {
    app.get("/favicon.ico")
        .header("host", "localhost:8000")
        .await
        .assert_ok();
    app.get("/favicon.ico")
        .header("host", "evil.example")
        .await
        .assert_status(400);
}
