use laravel::testing::prelude::*;

fn asked_to_listen_everywhere() -> Application {
    app::testing::configure().with_env("SERVER_HOST", "0.0.0.0").create()
}

#[laravel::test(app = asked_to_listen_everywhere)]
async fn the_server_only_listens_on_loopback(app: Application) {
    assert_eq!(app.config().server.host, "127.0.0.1");
}
