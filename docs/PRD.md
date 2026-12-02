# BurstHunter: PRD

> Local, private "best shot" picker for burst-heavy photo folders.
> Built with Laravel Rust (beta). Runs on `127.0.0.1`, never touches the cloud.

---

## 1. Problem

Parents and photographers shoot in bursts.
One good moment becomes 8 to 30 near-identical photos.
Most are blurry, blinking, or duplicates, and they eat storage (iCloud, Google One).
Sorting by hand takes hours, so nobody does it.

## 2. Solution

Point BurstHunter at a folder.
It groups bursts and duplicates, scores every shot, and pre-selects the best one per group.
You review fast with the keyboard, then press Apply.
Rejects are **moved** to a review folder, never deleted. Everything is undoable.

## 3. Users

- **Primary:** Lax, a parent with thousands of baby photos on a Mac (M-series).
- **Secondary (later):** photographers culling a shoot before publishing to a gallery.

## 4. Principles (non-negotiable)

1. **Never delete. Never modify originals.** Only move, with a manifest for undo.
2. **100% local.** Bind to `127.0.0.1` only. No telemetry, no external calls at runtime.
3. **No paid APIs, no AI in v1.** Classic image processing only.
4. **Fast.** Rust does the heavy lifting; the UI never blocks during a scan.
5. **Showcase Laravel Rust.** Use its routing, models, migrations, queues, Inertia, and (if practical) broadcasting the idiomatic way.

## 5. Scope

### v1 (this build): MUST
| ID | Feature | Acceptance criteria |
|---|---|---|
| F1 | Add library | User types an absolute folder path; app validates it exists and is readable; recent libraries listed on Home. |
| F2 | Scan | Background queue job walks the folder (recursive, skips hidden and `_bursthunter_review`), supports `.jpg .jpeg .png .webp`. Progress visible in UI. Re-scan only processes new/changed files (path + size + mtime). |
| F3 | Capture time | EXIF `DateTimeOriginal`, fallback to file mtime. |
| F4 | Fingerprint | Perceptual hash per photo (`image_hasher` crate, gradient/dHash, 8x8 or 16x16). |
| F5 | Quality score | Sharpness = variance of Laplacian on grayscale, longest edge downscaled to 512px. Exposure penalty from % of clipped pixels (<5 or >250). Score normalised 0 to 100 within its group. |
| F6 | Grouping | Sort by capture time. Same group if gap ≤ `burst_gap_secs` (default 2) AND hash distance ≤ `similar_threshold` (default 10). Separately, exact/near duplicates (distance ≤ 4) anywhere in the library are grouped too. Singletons are not shown in review. |
| F7 | Auto-pick | Highest score in each group is marked `keep`; the rest `reject`. |
| F8 | Review UI | Grid of groups, best shot highlighted. Click to toggle keep/reject. Keyboard: `←/→` prev/next group, `1-9` set keeper, `k` keep all in group, `x` reject all but keeper, `Enter` next group. Shows score + sharpness under each thumb. |
| F9 | Apply | Moves all `reject` files into `<library>/_bursthunter_review/<batch-timestamp>/` keeping relative paths. Writes `manifest.json` (from → to, size). Shows "X photos, Y MB moved". |
| F10 | Undo | Restores the last batch from its manifest. Refuses if a destination path now exists. |
| F11 | Thumbnails | 400px JPEG thumbnails cached in the app data dir, keyed by content hash. Never written into the library folder. |
| F12 | Safe file serving | `/photos/{id}/thumb` and `/photos/{id}/full` stream only files whose canonical path is inside a registered library. Path traversal is impossible. |

### v1: MUST, Apple Photos as a source (macOS only)
Two source types: **Folder** (above) and **Apple Photos library**. The engine works on a `Source` abstraction so grouping/scoring code is shared.

| ID | Feature | Acceptance criteria |
|---|---|---|
| P1 | Add Photos library | Home offers "Apple Photos" next to "Folder". Default path `~/Pictures/Photos Library.photoslibrary`, editable (users can have several libraries). |
| P2 | Read-only access | Never write inside the `.photoslibrary` package. Copy `database/Photos.sqlite` (+ `-wal`, `-shm` if present) to the app data dir and read the copy. Detect schema at runtime (recent macOS: `ZASSET` table; older: `ZGENERICASSET`) and record findings in `DECISIONS.md`. Read per asset: UUID, filename, directory, capture date, width, height, trashed flag, hidden flag. Skip trashed assets. |
| P3 | Originals | Resolve the original at `originals/<dir>/<file>`. If missing (iCloud "Optimize Mac Storage"), fall back to the largest local derivative under `resources/derivatives/`; if none, count as "not downloaded" and show that number in the UI. |
| P4 | Permissions | If reading fails with a permission error, show a clear screen: "Give Full Disk Access to <the terminal/app running BurstHunter> in System Settings → Privacy & Security", with a Retry button. |
| P5 | Apply = album, not move | For Photos sources, Apply **never moves or deletes files**. It adds all rejects to an album named `BurstHunter – Review <date>` via `osascript` (Photos AppleScript, media item ids from asset UUIDs), plus a `BurstHunter – Best <date>` album of keepers. The user deletes from the review album inside Photos themselves, so iCloud sync stays correct. First run triggers macOS's Automation permission prompt; handle refusal with a clear message. |
| P6 | Undo for Photos | Undo deletes the albums BurstHunter created (albums only, never media items). |
| P7 | Re-scan | Detect new/changed assets by UUID + modification date. |

### v1: SHOULD
| ID | Feature | Acceptance criteria |
|---|---|---|
| S1 | HEIC (macOS) | If `sips` exists, convert `.heic/.heif` to a cached JPEG for decoding and thumbnails. Otherwise skip with a counted "unsupported" note. |
| S2 | Live progress | Use Laravel Rust broadcasting if it works locally without extra services; else poll `/libraries/{id}/status` every 1s. Record the choice in `DECISIONS.md`. |
| S3 | Settings | Edit `burst_gap_secs` and `similar_threshold` per library; "Regroup" re-runs grouping without rehashing. |
| S4 | Stats | Home shows per library: photos, groups, rejects pending, MB reclaimable. |

### Later (NOT in this build)
- Face quality (eyes open, smile) via Apple Vision (`objc2`) on macOS, ONNX elsewhere.
- Packaging as a native Mac app (Tauri).
- Google Photos import (via Takeout folder works today as a Folder source).
- A Swift/PhotoKit helper (only if the SQLite + AppleScript route proves unreliable).
- Deleting anything.

## 6. Tech

- **Framework:** Laravel Rust (beta, 0.x). Official only: installed via `curl -fsSL https://laravel.com/install.sh | sh`, app created with `laravel new app --rust`. **Do not use** the unofficial `portside-labs/laravel-rust` port.
- **Requirements:** Rust ≥ 1.99, Node.js LTS, Git, macOS (primary) or Linux.
- **Database:** SQLite (switch from the default PostgreSQL via the Cargo feature the docs describe).
- **Frontend:** the default Inertia + React + TypeScript + Tailwind stack the skeleton ships.
- **Engine:** a separate, framework-free Rust library crate `bursthunter-engine` inside the repo. All image logic lives here, with unit tests. The Laravel Rust app calls it. (This keeps it reusable for a Tauri app later.)
- **Suggested crates (engine):** `image`, `image_hasher`, `kamadak-exif`, `walkdir`, `rayon`, `serde`, `thiserror`. Pick current versions; verify they compile.

### Data model (adapt names to Laravel Rust conventions)
- `libraries`: id, kind (folder/apple_photos), path (unique, canonical), name, burst_gap_secs, similar_threshold, status (idle/scanning/grouping/ready/error), progress_done, progress_total, error, timestamps
- `photos`: id, library_id, asset_uuid (nullable, Photos only), rel_path (resolved local file), size_bytes, mtime, captured_at, width, height, phash (hex), sharpness, exposure_penalty, score, group_id (nullable), decision (keep/reject/none), moved_batch_id (nullable), timestamps
- `groups`: id, library_id, kind (burst/duplicate), best_photo_id, size, timestamps
- `batches`: id, library_id, manifest_path, files_moved, bytes_moved, undone_at, timestamps

### Routes
| Method | Path | Purpose |
|---|---|---|
| GET | `/` | Home: libraries + stats + add form |
| POST | `/libraries` | Add library (validate path) |
| POST | `/libraries/{id}/scan` | Dispatch scan job |
| GET | `/libraries/{id}/status` | JSON progress |
| GET | `/libraries/{id}/review` | Review page (paginated groups) |
| POST | `/photos/{id}/decision` | keep / reject |
| POST | `/groups/{id}/decision` | keep-all / reject-others |
| POST | `/libraries/{id}/apply` | Move rejects, create batch |
| POST | `/batches/{id}/undo` | Undo batch |
| GET | `/photos/{id}/thumb` and `/full` | Safe image streaming |

## 7. Definition of done

- `scripts/verify.sh` passes (fmt, clippy `-D warnings`, all tests, frontend build).
- Engine tests pass on generated fixtures: bursts grouped correctly, blurred copy scores lower than sharp original, duplicates detected, no false group across a >2s gap with different content.
- End-to-end smoke test (scripted, on fixtures): add library → scan → review JSON shows expected groups → apply → files are in `_bursthunter_review` → undo → files restored byte-identical (checksum).
- `cargo run --release` produces one binary; README explains run in 3 commands.
- `docs/DEMO.md`: a 60-second demo script for a showcase video.

## 8. Out of scope / risks

- Laravel Rust is beta: APIs may differ from any example. **Always read the bundled docs for the installed version.**
- Browser cannot open a native folder picker that returns a path; v1 uses a typed path + recents.
- RAW formats (CR3, NEF, ARW) unsupported in v1.
- Apple Photos' database schema is private and changes between macOS versions. Detect, don't assume; fail with a clear message rather than guessing.
- Photos AppleScript can be slow for thousands of items: add to albums in chunks of 200.
- Agents cannot test the Photos source on Linux/CI. Engine logic is tested with a fake fixture `.photoslibrary` (generated SQLite with the detected schema shape + originals folder). Real-library testing is a manual checklist in `docs/MANUAL_TESTS.md`.
