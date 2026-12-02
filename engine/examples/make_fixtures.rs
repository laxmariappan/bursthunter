//! Writes the deterministic test photos and `expected.json`.
//!
//! `cargo run -p bursthunter-engine --example make_fixtures -- <out>`

use std::path::PathBuf;
use std::process::ExitCode;

use bursthunter_engine::fixtures;

fn main() -> ExitCode {
    let mut args = std::env::args_os().skip(1);
    let (Some(out), None) = (args.next().map(PathBuf::from), args.next()) else {
        eprintln!("usage: make_fixtures <out-dir>   (for example .bursthunter-data/fixtures/default)");
        return ExitCode::from(2);
    };
    match fixtures::generate(&out) {
        Ok(expected) => {
            println!(
                "{} photos, {} groups, {} singles in {} (see {})",
                expected.files.len(),
                expected.groups.len(),
                expected.singles.len(),
                out.display(),
                fixtures::EXPECTED_FILE
            );
            ExitCode::SUCCESS
        }
        Err(error) => {
            eprintln!("make_fixtures: {error}");
            ExitCode::FAILURE
        }
    }
}
