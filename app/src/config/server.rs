use laravel::config::server::Server;
use laravel::config::{self, Env};

#[config::section]
fn server(env: &Env) -> Server {
    // Set in code, not `.env`: BurstHunter serves private photos, so no environment may widen it.
    Server {
        host: "127.0.0.1".to_owned(),
        ..Server::from_env(env)
    }
}
