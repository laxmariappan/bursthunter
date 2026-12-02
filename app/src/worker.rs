//! Starts a queue worker next to the server, so that scans run without a second command.

use std::ffi::OsString;
use std::io;
use std::process::{Child, Command, Stdio};
use std::thread;

use laravel::config::Env;

/// `false` leaves the worker to someone else, as `npm run dev` does.
pub const SWITCH: &str = "BURSTHUNTER_WORKER";
/// Set for the worker a server starts, whose standard input is a pipe held by that server.
const LINKED: &str = "BURSTHUNTER_LINKED_WORKER";

/// Whether this command line serves requests, and nothing says that a worker runs already.
pub fn is_wanted(arguments: &[OsString], env: &Env) -> bool {
    let command = arguments
        .iter()
        .find(|argument| !argument.as_encoded_bytes().starts_with(b"-"));
    let asks_about = |argument: &OsString| ["-h", "--help", "-V", "--version"].iter().any(|flag| argument == flag);
    !arguments.iter().any(asks_about)
        && command.is_none_or(|command| command == "serve")
        && env.get::<bool>(SWITCH) != Some(false)
}

/// A worker that lives only as long as this value, or this process.
pub struct Worker(Child);

impl Worker {
    pub fn start() -> io::Result<Self> {
        Command::new(std::env::current_exe()?)
            .args(["queue:work", "--sleep=1"])
            .env(LINKED, "1")
            .stdin(Stdio::piped())
            .spawn()
            .map(Self)
    }
}

impl Drop for Worker {
    fn drop(&mut self) {
        // Closing the pipe tells the worker to leave. A job it was running is taken up again later.
        drop(self.0.stdin.take());
        let _ = self.0.wait();
    }
}

/// In a worker that a server started, ends this process as soon as the server is gone, however it went.
/// Returns whether this is such a worker.
pub fn follow_server() -> bool {
    let linked = std::env::var_os(LINKED).is_some();
    if linked {
        thread::spawn(|| {
            let _ = io::copy(&mut io::stdin().lock(), &mut io::sink());
            std::process::exit(0);
        });
    }
    linked
}
