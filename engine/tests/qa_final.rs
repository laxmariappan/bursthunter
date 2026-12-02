//! QA probe for the final review: a real `kill` of an undo on an exFAT disk image.
//!
//! `apply.rs::an_undo_killed_on_exfat_can_be_run_again` fails whenever the kill lands between claiming a name and
//! filling it, which leaves the documented empty reservation. This probe allows exactly that state (an empty file
//! with its claim note) and checks what matters: running undo again restores every byte.
//!
//! `cargo test --test qa_final -- --ignored --nocapture`

#![cfg(target_os = "macos")]

mod common;

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant};

use bursthunter_engine::apply::{self, Reject};
use bursthunter_engine::scan::scan;
use common::temp_dir;
use sha2::{Digest, Sha256};

const CHILD_LIBRARY: &str = "BH_QA_UNDO_LIBRARY";
const CHILD_MANIFEST: &str = "BH_QA_UNDO_MANIFEST";
const NAME: &str = "an_empty_reservation_left_by_a_real_kill_is_recovered";
const ATTEMPTS: usize = 30;
const WANTED: usize = 2;

/// A mounted exFAT image, detached when dropped.
struct ExFat(PathBuf);

impl ExFat {
    fn mount(image: &Path, at: &Path) -> Self {
        let run = |args: &[&std::ffi::OsStr]| {
            let status = Command::new("/usr/bin/hdiutil").args(args).output().unwrap().status;
            assert!(status.success(), "hdiutil {args:?}");
        };
        run(&[
            "create".as_ref(),
            "-size".as_ref(),
            "100m".as_ref(),
            "-fs".as_ref(),
            "ExFAT".as_ref(),
            "-volname".as_ref(),
            "BHQA".as_ref(),
            image.as_os_str(),
        ]);
        fs::create_dir_all(at).unwrap();
        run(&[
            "attach".as_ref(),
            "-nobrowse".as_ref(),
            "-mountpoint".as_ref(),
            at.as_os_str(),
            image.as_os_str(),
        ]);
        Self(at.to_path_buf())
    }
}

impl Drop for ExFat {
    fn drop(&mut self) {
        let _ = Command::new("/usr/bin/hdiutil").arg("detach").arg(&self.0).output();
    }
}

fn content(name: &str) -> Vec<u8> {
    vec![name.as_bytes()[0]; 8 * 1024 * 1024]
}

/// Returns whether the kill left an empty reservation at an original path.
fn kill_and_recover() -> bool {
    let tmp = temp_dir();
    let card = tmp.path().join("card");
    let _mounted = ExFat::mount(&tmp.path().join("card.dmg"), &card);
    let names = ["a.jpg", "b.jpg"];
    for name in names {
        fs::write(card.join(name), content(name)).unwrap();
    }
    let found = scan(&card).unwrap().files;
    let rejects: Vec<Reject> = names
        .iter()
        .map(|name| {
            let digest: String = Sha256::digest(content(name))
                .iter()
                .map(|b| format!("{b:02x}"))
                .collect();
            let rel_path = PathBuf::from(name);
            Reject {
                stamp: found.iter().find(|f| f.rel_path == rel_path).unwrap().stamp(),
                rel_path,
                content_hash: digest.parse().unwrap(),
            }
        })
        .collect();
    let report = apply::apply(&card, &rejects).unwrap();
    assert!(report.failed.is_empty(), "{:?}", report.failed);
    let manifest = report.manifest_path.unwrap();

    let mut child = Command::new(std::env::current_exe().unwrap())
        .args([NAME, "--exact", "--ignored"])
        .env(CHILD_LIBRARY, &card)
        .env(CHILD_MANIFEST, &manifest)
        .spawn()
        .unwrap();
    let started = Instant::now();
    // The reservation shows up as the first original name.
    while !names.iter().any(|name| card.join(name).exists()) && child.try_wait().unwrap().is_none() {
        assert!(started.elapsed() < Duration::from_secs(60), "undo never started");
        std::hint::spin_loop();
    }
    child.kill().unwrap();
    child.wait().unwrap();

    let mut reserved = false;
    for name in names {
        if let Ok(left) = fs::read(card.join(name))
            && left != content(name)
        {
            assert!(left.is_empty(), "{name}: a partial file of {} bytes", left.len());
            let noted = fs::read_dir(&card).unwrap().any(|e| {
                let file = e.unwrap().file_name();
                file.to_string_lossy().starts_with(".bursthunter-claim-")
            });
            assert!(noted, "{name}: an empty file without a claim note");
            reserved = true;
        }
    }

    let again = apply::undo(&card, &manifest).unwrap();
    assert!(again.failed.is_empty() && again.missing.is_empty(), "{again:?}");
    for name in names {
        assert!(fs::read(card.join(name)).unwrap() == content(name), "{name}");
    }
    let hidden: Vec<_> = fs::read_dir(&card)
        .unwrap()
        .map(|e| e.unwrap().file_name())
        .filter(|n| n.to_string_lossy().starts_with(".bursthunter"))
        .collect();
    assert!(hidden.is_empty(), "{hidden:?}");
    reserved
}

#[test]
#[ignore = "mounts disk images and kills a child process; run with --ignored"]
fn an_empty_reservation_left_by_a_real_kill_is_recovered() {
    if let (Some(root), Some(manifest)) = (std::env::var_os(CHILD_LIBRARY), std::env::var_os(CHILD_MANIFEST)) {
        apply::undo(Path::new(&root), Path::new(&manifest)).unwrap();
        return;
    }
    let mut hit = 0;
    for attempt in 1..=ATTEMPTS {
        if kill_and_recover() {
            hit += 1;
            println!("attempt {attempt}: empty reservation left, then recovered");
        }
        if hit == WANTED {
            break;
        }
    }
    assert!(hit > 0, "no kill landed in the window in {ATTEMPTS} attempts");
}
