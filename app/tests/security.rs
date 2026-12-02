use laravel::testing::prelude::*;

fn with_a_form_route() -> Application {
    app::testing::configure()
        .with_routing(|routing, _| {
            routing.web(|route| {
                route.post("/form", async || "saved");
            });
        })
        .create()
}

fn with_database_sessions() -> Application {
    app::testing::configure()
        .with_env("SESSION_DRIVER", "database")
        .create()
}

#[laravel::test(app = with_a_form_route)]
async fn cross_site_posts_are_rejected(app: Application) {
    app.post("/form").await.assert_ok();
    app.post("/form")
        .header("sec-fetch-site", "cross-site")
        .await
        .assert_status(419);
}

#[laravel::test]
async fn no_other_origin_may_read_a_response(app: Application) {
    for path in ["/", "/api/anything"] {
        app.get(path)
            .header("origin", "http://evil.example")
            .await
            .assert_header_missing("access-control-allow-origin");
    }
}

#[laravel::test(app = with_database_sessions)]
async fn sessions_work_in_the_database_without_accounts(app: Application) {
    app.get("/").await.assert_ok();
}
