//! What `main` needs to know about the command line before the framework reads it.

use std::ffi::{OsStr, OsString};
use std::net::IpAddr;

/// The command the framework will run, or `None` for a request for help or the version. As in the framework, a
/// line that names no command, or goes straight to an option such as `--port`, means `serve`.
pub fn command(arguments: &[OsString]) -> Option<&OsStr> {
    const ASKS_ABOUT: [&str; 4] = ["-h", "--help", "-V", "--version"];
    if arguments
        .iter()
        .any(|argument| ASKS_ABOUT.iter().any(|flag| argument == flag))
    {
        return None;
    }
    match arguments.iter().find(|argument| !is_global_option(argument)) {
        Some(first) if !first.as_encoded_bytes().starts_with(b"-") => Some(first),
        _ => Some(OsStr::new("serve")),
    }
}

/// The first `--host` that other machines could reach. `serve --host` overrides the loopback address set in
/// `config/server.rs`, and a client on the network can claim `Host: 127.0.0.1` (PRD principle 2). Every command
/// line is searched, so that this does not depend on reading it exactly as the framework does.
pub fn refused_host(arguments: &[OsString]) -> Option<String> {
    let mut arguments = arguments.iter().map(|argument| argument.to_string_lossy());
    while let Some(argument) = arguments.next() {
        let host = if argument == "--host" {
            arguments.next()?
        } else if let Some(host) = argument.strip_prefix("--host=") {
            host.to_owned().into()
        } else {
            continue;
        };
        if !is_loopback(&host) {
            return Some(host.into_owned());
        }
    }
    None
}

fn is_loopback(host: &str) -> bool {
    host == "localhost" || host.parse::<IpAddr>().is_ok_and(|address| address.is_loopback())
}

/// The options that may come before a command's name (`console.md`).
fn is_global_option(argument: &OsStr) -> bool {
    argument
        .to_str()
        .is_some_and(|argument| match argument.strip_prefix("--") {
            Some(long) => ["no-interaction", "quiet", "verbose"].contains(&long),
            None => argument
                .strip_prefix('-')
                .is_some_and(|flags| !flags.is_empty() && flags.chars().all(|flag| "nqv".contains(flag))),
        })
}
