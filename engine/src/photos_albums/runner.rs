//! Running scripts with `osascript`.

use std::io::{self, ErrorKind, Read, Write};
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::thread;
use std::time::{Duration, Instant};

/// Where macOS keeps `osascript`. Not looked up in `PATH`.
const OSASCRIPT: &str = "/usr/bin/osascript";
/// How long the scripts give Photos to answer one Apple event.
pub(super) const EVENT_TIMEOUT: Duration = Duration::from_secs(300);
/// The process is only killed as a last resort: after one event has had its whole time (the script then fails by
/// itself, with a better error), plus time for every argument, as a script may send several events for each.
const BASE_LIMIT: Duration = EVENT_TIMEOUT.saturating_add(Duration::from_secs(30));
const LIMIT_PER_ARGUMENT: Duration = Duration::from_secs(10);

/// A constant script and the arguments it is run with.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Script {
    source: &'static str,
    args: Vec<String>,
}

impl Script {
    pub(super) fn new(source: &'static str, args: Vec<String>) -> Self {
        Self { source, args }
    }

    pub fn source(&self) -> &'static str {
        self.source
    }

    /// The script's `argv`.
    pub fn args(&self) -> &[String] {
        &self.args
    }
}

#[derive(Debug, Clone, Default)]
pub struct ScriptOutput {
    pub success: bool,
    pub stdout: String,
    pub stderr: String,
}

pub trait ScriptRunner {
    /// Runs the script to its end. An [`ErrorKind::TimedOut`] error means it was given up on.
    fn run(&self, script: &Script) -> io::Result<ScriptOutput>;
}

/// The real thing. The first script that talks to Photos makes macOS ask the user for permission. **Tests must
/// not run album scripts with it.**
#[derive(Debug, Clone)]
pub struct Osascript {
    program: PathBuf,
    /// Makes the program read its script from standard input and take what follows as arguments.
    from_stdin: &'static str,
    base_limit: Duration,
    limit_per_argument: Duration,
}

impl Osascript {
    /// `None` where `osascript` is not installed.
    pub fn find() -> Option<Self> {
        let program = PathBuf::from(OSASCRIPT);
        program.is_file().then_some(Self {
            program,
            from_stdin: "-",
            base_limit: BASE_LIMIT,
            limit_per_argument: LIMIT_PER_ARGUMENT,
        })
    }

    /// How long `script` may run in all.
    fn limit(&self, script: &Script) -> Duration {
        let arguments = u32::try_from(script.args.len()).unwrap_or(u32::MAX);
        self.base_limit
            .saturating_add(self.limit_per_argument.saturating_mul(arguments))
    }
}

impl ScriptRunner for Osascript {
    fn run(&self, script: &Script) -> io::Result<ScriptOutput> {
        let mut child = Command::new(&self.program)
            .arg(self.from_stdin)
            .args(&script.args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()?;
        let result = talk(&mut child, script.source, self.limit(script));
        if result.is_err() {
            // It may have ended meanwhile.
            let _ = child.kill();
            let _ = child.wait();
        }
        result
    }
}

fn talk(child: &mut Child, source: &str, timeout: Duration) -> io::Result<ScriptOutput> {
    let stdout = collect(child.stdout.take());
    let stderr = collect(child.stderr.take());
    if let Some(mut stdin) = child.stdin.take() {
        stdin.write_all(source.as_bytes())?;
    }
    let deadline = Instant::now() + timeout;
    let status = loop {
        if let Some(status) = child.try_wait()? {
            break status;
        }
        if Instant::now() >= deadline {
            return Err(ErrorKind::TimedOut.into());
        }
        thread::sleep(Duration::from_millis(20));
    };
    let text = |reader: thread::JoinHandle<io::Result<Vec<u8>>>| {
        let bytes = reader
            .join()
            .map_err(|_| io::Error::other("reading the reply failed"))??;
        io::Result::Ok(String::from_utf8_lossy(&bytes).into_owned())
    };
    Ok(ScriptOutput {
        success: status.success(),
        stdout: text(stdout)?,
        stderr: text(stderr)?,
    })
}

/// Reads on a thread of its own, so that a long reply cannot block the script.
fn collect(pipe: Option<impl Read + Send + 'static>) -> thread::JoinHandle<io::Result<Vec<u8>>> {
    thread::spawn(move || {
        let mut bytes = Vec::new();
        if let Some(mut pipe) = pipe {
            pipe.read_to_end(&mut bytes)?;
        }
        Ok(bytes)
    })
}

// A shell stands in for `osascript`.
#[cfg(all(test, unix))]
mod tests {
    use super::*;

    fn shell(timeout: Duration) -> Osascript {
        Osascript {
            program: PathBuf::from("/bin/sh"),
            from_stdin: "-s",
            base_limit: timeout,
            limit_per_argument: Duration::ZERO,
        }
    }

    #[test]
    fn passes_the_script_on_stdin_and_the_data_as_arguments() {
        let script = Script::new(
            "printf %s \"$1\"; echo oops >&2; exit 3",
            vec!["$(false) \"x\"".to_owned()],
        );
        let output = shell(Duration::from_secs(10)).run(&script).unwrap();
        assert!(!output.success);
        assert_eq!(output.stdout, "$(false) \"x\"");
        assert_eq!(output.stderr, "oops\n");
    }

    /// The real `osascript`, with a script that talks to no application.
    #[cfg(target_os = "macos")]
    #[test]
    fn osascript_hands_arguments_over_unchanged() {
        let source = "on run argv\nreturn (item 1 of argv) & linefeed & (item 2 of argv)\nend run\n";
        let args = ["BurstHunter \u{2013} x", "\" & (do shell script \"false\") & \""];
        let script = Script::new(source, args.map(str::to_owned).to_vec());
        let output = Osascript::find().unwrap().run(&script).unwrap();
        assert!(output.success, "{}", output.stderr);
        assert_eq!(output.stdout, format!("{}\n{}\n", args[0], args[1]));
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn a_slow_chunk_is_not_killed_before_its_events_time_out() {
        let osascript = Osascript::find().unwrap();
        let one = osascript.limit(&Script::new("", vec![String::new()]));
        let chunk = osascript.limit(&Script::new("", vec![String::new(); super::super::CHUNK + 1]));
        assert!(one > EVENT_TIMEOUT);
        assert!(chunk >= EVENT_TIMEOUT * 6);
    }

    #[test]
    fn gives_up_on_a_script_that_takes_too_long() {
        let script = Script::new("exec sleep 30", Vec::new());
        let started = Instant::now();
        let error = shell(Duration::from_millis(100)).run(&script).unwrap_err();
        assert_eq!(error.kind(), ErrorKind::TimedOut);
        assert!(started.elapsed() < Duration::from_secs(10));
    }
}
