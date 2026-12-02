use std::ffi::OsString;
use std::process::Command;

use app::command_line;
use laravel::testing::prelude::*;

fn asked_to_listen_everywhere() -> Application {
    app::testing::configure().with_env("SERVER_HOST", "0.0.0.0").create()
}

#[laravel::test(app = asked_to_listen_everywhere)]
async fn the_server_only_listens_on_loopback(app: Application) {
    assert_eq!(app.config().server.host, "127.0.0.1");
}

fn refused(line: &str) -> Option<String> {
    command_line::refused_host(&line.split(' ').map(OsString::from).collect::<Vec<_>>())
}

#[laravel::test]
fn a_loopback_host_may_be_asked_for() {
    for line in [
        "",
        "serve",
        "serve --port 9000",
        "serve --host 127.0.0.1",
        "serve --host=127.0.0.2 --port=9000",
        "serve --host ::1",
        "--host=localhost",
    ] {
        assert_eq!(refused(line), None, "{line}");
    }
}

#[laravel::test]
fn a_host_that_others_could_reach_is_refused() {
    for (line, host) in [
        ("serve --host 0.0.0.0", "0.0.0.0"),
        ("serve --host=0.0.0.0", "0.0.0.0"),
        ("--host 192.168.1.20", "192.168.1.20"),
        ("-v serve --port 9000 --host=::", "::"),
        ("serve --host ::ffff:127.0.0.1", "::ffff:127.0.0.1"),
        ("serve --host my-mac.local", "my-mac.local"),
        ("serve --host localhost.evil.example", "localhost.evil.example"),
        ("serve --host=", ""),
        ("serve --host 127.0.0.1 --host 0.0.0.0", "0.0.0.0"),
        ("serve --host --host=0.0.0.0", "--host=0.0.0.0"),
    ] {
        assert_eq!(refused(line).as_deref(), Some(host), "{line}");
    }
}

#[laravel::test]
fn the_binary_refuses_such_a_host_before_doing_anything() -> laravel::Result<()> {
    // `list` never opens a socket, and 192.0.2.1 (reserved for documentation) is no address of this machine: even
    // without the check, nothing could start listening here.
    let output = Command::new(env!("CARGO_BIN_EXE_app"))
        .args(["list", "--host=192.0.2.1"])
        .output()?;

    assert!(!output.status.success());
    let errors = String::from_utf8_lossy(&output.stderr);
    assert!(errors.contains("refusing `--host 192.0.2.1`"), "{errors}");

    Ok(())
}
