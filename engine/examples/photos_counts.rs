//! Reads a Photos library and prints the table it found and counts. Never names, dates or UUIDs, so the output
//! can be shared. The library is not changed. See `docs/MANUAL_TESTS.md`.
//!
//! `cargo run --manifest-path engine/Cargo.toml --example photos_counts -- <library> <cache dir>`

use std::path::PathBuf;
use std::process::ExitCode;

use bursthunter_engine::photos_source::read;

fn main() -> ExitCode {
    let mut args = std::env::args_os().skip(1).map(PathBuf::from);
    let (Some(library), Some(cache), None) = (args.next(), args.next(), args.next()) else {
        eprintln!("usage: photos_counts <library.photoslibrary> <cache dir>");
        return ExitCode::from(2);
    };
    match read(&library, &cache) {
        Ok(listing) => {
            println!("table: {}", listing.table.name());
            println!("local: {}", listing.counts.local());
            println!("{:#?}", listing.counts);
            ExitCode::SUCCESS
        }
        Err(error) => {
            eprintln!("{error}");
            ExitCode::FAILURE
        }
    }
}
