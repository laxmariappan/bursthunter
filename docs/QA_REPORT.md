# QA report

## Final review (T6.4, 2026-12-02, HEAD 2f570ea plus `engine/tests/qa_final.rs`)

Verdict: **FAIL on one paperwork item, no product must-fix**. Every folder-source MUST passes. Real Apple Photos behaviour is unverified, and `docs/BLOCKERS.md` only covers part of it (entry T2.1: the schema). T6.4 requires every MUST to pass or be listed there (final fix 1).

### Summary

| ID | Result | Evidence |
|---|---|---|
| F1 add library | PASS | `a_folder_is_added_under_its_canonical_path`, `paths_that_are_not_usable_folders_are_refused`; recents ordered newest first (`handlers/home.rs`); live add in the demo run |
| F2 scan | PASS | `skips_hidden_entries_review_folders_and_photos_libraries`, `a_folder_rescan_analyses_only_new_and_changed_files`, `scanning_again_changes_nothing_and_keeps_decisions`; smoke: 25 of 25 |
| F3 capture time | PASS | `exif_time_with_offset_and_subseconds_beats_mtime`, `without_exif_the_mtime_is_used` |
| F4 fingerprint | PASS | `perceptual_hashes_separate_scenes_at_the_prd_thresholds` |
| F5 quality score | PASS | `blurred_scores_lower_than_sharp_for_every_sigma`, `clipping_means_below_5_or_above_250`; small photos are scaled up to 512px (recorded) |
| F6 grouping | PASS | `fixtures_are_grouped_and_picked_exactly_as_expected`; recorded departures: first-shot comparison, duplicates also need the same shape and signature |
| F7 auto-pick | PASS | smoke: best kept, others rejected, keeper has the highest score; near-equal scores favour the larger picture (recorded) |
| F8 review UI | PASS | live: keys `1 3 Enter k x`, Caps Lock, lightbox and `Esc`; screen equals database. `←` `→` driven too. Score and sharpness: M5 reading. No component tests |
| F9 apply | PASS | smoke: exactly 15 rejects moved, manifest from, to, size, SHA-256; live "Moved 15 photos" |
| F10 undo | PASS | smoke and live byte-identical; `undo_refuses_when_something_is_in_the_way` |
| F11 thumbnails | PASS | `the_longest_edge_becomes_400_and_the_shape_is_kept`, `the_cache_may_not_be_inside_the_library` |
| F12 safe serving | PASS | `tests/images.rs`; live release traversal probes 404; `nosniff` and `cross-origin-resource-policy: same-origin` (`photo_files.rs`) |
| P1 add Photos library | PASS | live: "Apple Photos" next to "Folder", default path prefilled from `HOME`; `a_photos_library_is_added_without_touching_it` (fake) |
| P2 read-only access | UNVERIFIED (real) | passes on fakes: `reads_a_library_in_use_without_changing_it_and_removes_the_copy`, `a_whole_photos_scan_with_thumbnails_leaves_the_library_untouched`; real schema never read |
| P3 originals | UNVERIFIED (real) | passes on fakes: `the_largest_picture_among_the_derivatives_stands_in`; iCloud-optimised library never seen |
| P4 permissions | UNVERIFIED (real) | passes simulated: `a_refused_copy_is_a_permission_error`; M5 browser: help screen and Retry |
| P5 apply = album | UNVERIFIED (real) | passes on fake runner: `apply_fills_two_albums_and_undo_removes_them`, `a_refused_automation_prompt_is_explained`; album scripts never run against Photos |
| P6 undo = remove albums | UNVERIFIED (real) | passes on fake runner: `no_script_can_delete_a_media_item`, `undo_removes_by_id_and_says_what_happened_to_each` |
| P7 re-scan | UNVERIFIED (real) | passes on fakes: `a_photos_rescan_analyses_only_what_changed` |
| S1 HEIC | PASS | `sips_converts_a_real_heic_keeping_capture_time_and_orientation`, `without_a_converter_heic_is_unsupported`, `a_heic_photo_is_shown_as_its_jpeg_copy` |
| S2 live progress | PASS | polling, recorded; `the_status_endpoint_shows_progress_while_a_scan_runs` |
| S3 settings, regroup | PASS | `new_settings_regroup_the_library`, `regrouping_uses_the_new_settings_without_the_files` |
| S4 stats | PASS | `home_lists_libraries_with_their_stats`; smoke Home stats |
| §4.1 never delete or modify originals | PASS | smoke and live checksums; removals in product code are move internals (verified copy first) and own temp, cache and database-copy files |
| §4.2 local only | PASS | live release and smoke `lsof`: only `127.0.0.1`; foreign `Host` 400; cross-site POST 419; non-loopback `--host` refused (`tests/server.rs`); no browser request left loopback |
| §4.3 no paid APIs or AI | PASS | none in app or engine code; `reqwest` comes in with the framework and no app code calls it |
| §4.4 fast, UI never blocks | PASS | scan, apply, undo are queue jobs; progress polled; benchmark in DECISIONS (not re-run) |
| §4.5 showcase Laravel Rust | PASS | routing, models, migrations, queues, Inertia used; broadcasting not practical here (recorded) |
| §7 `scripts/verify.sh` | PASS | exit 0: 310 passed, 0 failed, 3 ignored (tail below) |
| §7 engine tests on fixtures | PASS | grouping exact, blurred lower, `near_duplicates_are_found_at_any_distance_in_time`, `different_content_is_never_grouped` |
| §7 end-to-end smoke | PASS | `scripts/smoke.sh` exit 0, headless Chrome included |
| §7 release run, README in 3 commands | PASS | fresh clone: `npm ci && npm run build` 3 s, `cargo build --release` 81 s, `cargo run --release -- --port <free>` serves 200. One executable that needs `public/` and `resources/views/` beside it (README says so) |
| §7 `docs/DEMO.md` | PASS | every on-screen step driven in headless Chrome on the release binary; the 60 s timing was not measured |

### Earlier must-fixes and follow-ups

| Finding | Now | How checked |
|---|---|---|
| M1 must 1: interrupted undo | CLOSED | unit tests in `engine/src/apply/tests.rs`; real kill on exFAT: `qa_final` hit the empty reservation twice, undo recovered all bytes (but see final fix 2) |
| M3-M4 must 1: removed batch folder blocks undo | CLOSED | `tests/qa_m4.rs` (no longer ignored) and `a_batch_whose_folder_the_user_threw_away_can_be_forgotten` |
| M5 must 1: stale page drives Apply | CLOSED | live repros: (a) Back shows 15; with that reload blocked, confirming "4 photos" is refused, nothing moved; (b) second tab: refused, with the reason; (c) Back to Review equals database; (d) lost reply: "could not be confirmed", Apply disabled until a reload succeeds |
| M0 1-8 | CLOSED | `tests/hosts.rs`; demo API, channel and auth code gone; release reads no `.env`; preflight Node range; ignore rules; unwrap deny in both app roots |
| M1 2-5 | CLOSED | `the_batch_is_announced_before_anything_moves`, `a_subject_that_moved_in_front_of_the_same_backdrop_is_not_a_duplicate`, `a_copy_keeps_the_creation_date`, `undo_refuses_a_batch_folder_named_like_a_photos_library` |
| M2 1-7 | CLOSED | `tests/qa_m2.rs` (no longer ignored), `starting_removes_abandoned_copies_of_the_photos_database`, `another_open_library_leaves_no_albums_and_marks_nothing`; rest by reading |
| M3-M4 2-5 | CLOSED | `qa_m4`, `a_group_whose_keepers_photos_does_not_know_is_not_put_up_for_review`; queued apply no longer "stalled" (reading, `scanning.rs`); local `app/.env` has no `DATABASE_URL` |
| M5 2-5 | CLOSED | `forgetting_a_batch_does_not_bring_back_the_news_of_an_older_one`; live: message survives the next key, Caps Lock works; footer text and `Enter` on `<summary>` by reading |
| T6.1 note: `serve --host` | CLOSED | `the_binary_refuses_such_a_host_before_doing_anything` |

`engine/tests/qa_m1.rs`, cited in the M1 section, is not in the repository; its cases are covered by the tests above.

### Changes since the M5 review

- Apply fingerprint: compared under the write lock when queued and again in the job; the review page reads it before the groups. No gap found.
- `command_line`: `--port` without a command starts server, worker and migration (live, release). `--host` refusal checked by tests only.
- Release build and README: claims checked match behaviour. `app/README.md` development setup (`key:generate`, `migrate`, serve) works on a fresh clone.

### Safety rules

No product path deletes a user photo or writes inside a `.photoslibrary`; listeners are loopback only; traversal blocked; `unwrap()`/`expect()` denied outside tests and clippy is clean.

### Public repository audit (full history, 43 commits, and tracked files)

- No keys, tokens, application keys, private keys or `.env` files (only `app/.env.example`, empty key); no database, log or photo file ever committed.
- No home path with a real user name (only `/Users/you` and test placeholders). No WordPress or third-party product integration.
- Authors use a GitHub noreply address. The author's first name, a one-line family description (`docs/PRD.md`, users) and machine details (`docs/DECISIONS.md`) are published on purpose or by choice: owner to confirm.
- `.claude/settings.json` is public and pre-approves broad commands (`osascript`, `cp`, `mv`, `node`, `kill`) for anyone who runs the harness in this repository.

### Final fix list

1. **Must (docs only).** Add a `docs/BLOCKERS.md` entry for real Apple Photos behaviour (P2-P7), pointing to `docs/MANUAL_TESTS.md` steps 1-26.
2. Nice. `engine/tests/apply.rs`, `an_undo_killed_on_exfat_can_be_run_again` (ignored) is flaky: failed 2 of 7 runs (`a.jpg: a partial file of 0 bytes`) when the kill lands in the documented empty-reservation window, and then never checks recovery. Allow an empty file with its claim note.
3. Nice. `START_HERE.md` says the settings block "writing to ~/Pictures"; only the Edit and Write tools are denied there, not shell commands.
4. Nice. `.gitignore` does not list `.claude/settings.local.json` (ignored on this Mac only by a global rule).
5. Nice. `docs/MANUAL_TESTS.md`: the iCloud-optimised (P3) and re-scan (P7) checks sit only in the optional step 26.

### Limits

- No real Photos library, Full Disk Access prompt or album script. No non-loopback bind and no `SERVER_HOST` override was attempted.
- Live runs: temporary data folder and `DATABASE_URL`, automation off, generated fixtures, free ports; own processes and disk images gone afterwards; a server already on `127.0.0.1:8010` was left alone. Browser and server driver scripts were temporary.
- Release `lsof` showed only `127.0.0.1`, which settles the M0 live-socket blocker. The M3-M4 host-override blocker stays open.
- Linux untested.

### `scripts/verify.sh`, final 20 lines (exit 0)

```text

== app: types

== app: frontend build
transforming...
✓ 590 modules transformed.
rendering chunks...
computing gzip size...
public/build/manifest.json                        1.52 kB │ gzip:   0.35 kB
public/build/assets/app-DS2kFqq4.css             28.01 kB │ gzip:   5.95 kB
public/build/assets/Error-BvIA2D3A.js             0.60 kB │ gzip:   0.34 kB
public/build/assets/styles-CZvnXOUX.js            1.78 kB │ gzip:   0.84 kB
public/build/assets/Home-7RXuoqTx.js              9.88 kB │ gzip:   3.12 kB
public/build/assets/Review--Wh44Cg7.js           16.43 kB │ gzip:   5.86 kB
public/build/assets/usePendingPage-D9mpBvKv.js   19.41 kB │ gzip:   6.27 kB
public/build/assets/app-CAsj8w1a.js             346.16 kB │ gzip: 108.34 kB

✓ built in 1.75s

verify OK
```

The sections below are the earlier milestone reviews, as written at the time. For what is closed since, see the final review above.

## M0: preflight and scaffold (reviewed 2026-12-02, HEAD 194cde4)

Verdict: **PASS**, with follow-up fixes below. Live socket binding was not re-verified by this review (see Limits).

M0 touches no F, P or S feature IDs. It is reviewed against PRD §4, §6 and §7.

| Item | Result | Evidence |
|---|---|---|
| T0.1 preflight | PASS | `AUTO_INSTALL=0 bash scripts/preflight.sh` ends `Preflight OK` (see fix 5) |
| T0.2 repo and ignore rules | PASS | `git check-ignore`: `.env`, `.env.testing`, `.bursthunter-data/`, `target/`, `app/public/hot`, storage files are ignored (see fix 6) |
| T0.3 / §6 official framework | PASS | `app/Cargo.lock`: `laravel-rust*` 0.1.4 from crates.io; crate repository is `github.com/laravel/rust-framework`; no portside package |
| T0.4 / §6 SQLite | PASS | feature `database-sqlite` only; `sqlite3 -readonly .bursthunter-data/bursthunter.sqlite .tables` lists migrations, jobs, sessions, cache, users; `cargo tree -i sqlx-postgres` prints nothing |
| T0.5 / §4.2 loopback | PASS (test and code) | test `the_server_only_listens_on_loopback`; `app/src/config/server.rs:7`; `app/vite.config.ts:33` |
| T0.6 / §6 framework-free engine | PASS | `cargo tree` in `engine/` shows no dependencies |
| §4.1 never delete or modify originals | PASS (nothing yet) | no remove, rename, write, `unwrap()` or `expect()` matches in `app/src`, `app/database`, `engine/src` |
| §4.2 no external calls at runtime | PASS (static) | `app/resources/views/app.html` loads no remote asset; URL scan of sources and built assets shows only namespaces and text or click-through links; `opentelemetry` not in the dependency tree |
| §4.3 no paid APIs or AI | PASS | no such dependency in `app/Cargo.toml` or `engine/Cargo.toml` |
| §4.4, §4.5 | N/A | no scan or feature code yet |
| §7 `scripts/verify.sh` | PASS | exit 0, tail below |
| §7 other items | Not due | engine fixtures (M1), smoke, release, README, DEMO (M6). `scripts/smoke.sh` is a stub that exits 1 |
| Public repo hygiene | PASS | full history (`git log -p --all`): no home paths, keys, tokens or private keys; only `app/.env.example` among env files; authors use a GitHub noreply address |
| Auth routes | PASS | `route:list`: `/`, `/api/version`, `/broadcasting/auth`, `/_workflow/resume`, fallback. No login or register |
| Path traversal, `.photoslibrary` writes | N/A | no file-serving or Photos code yet |

### Fix list (none blocks M1)

1. **Host header is not checked (do before T4.2/T4.3).** The framework's `TrustHosts` skips all checks when `APP_ENV` is `local` or `testing` (`laravel-rust-http-0.1.4/src/http/middleware/hosts.rs`, `handle`), and `.env.example` ships `local`. A DNS-rebinding web page could then reach the app and, once `/photos/{id}/full` exists, read photos. `trust_hosts(...)` alone does not help in `local`. Add app middleware that allows only `127.0.0.1` and `localhost`, with a test. Found by reading source; not reproduced live.
2. Remove the demo API route and its CORS policy: `app/src/routes/api.rs:5`, `app/src/config/cors.rs:8-10` (`api/*`, any origin, method and header), `app/tests/api.rs`.
3. Remove other unused skeleton surface: `/broadcasting/auth` with `example-channel` (`app/src/routes/channels.rs:4`, `app/src/app.rs:21`), the session auth guard and `User` model (`app/src/app.rs:13-15`), `example_middleware`, and the Sentry section (`app/src/config/services.rs`).
4. `app/.env.example:4` sets `APP_DEBUG=true`, so a release run set up from it serves debug pages with stack traces and request data. The release path (T6.2, T6.3) must use `false`.
5. `scripts/preflight.sh:15` accepts Node 20, but `app/package.json` requires `^22.18.0 || ^24.11.0 || >=26`. `node-env.sh` hides this only where a newer Node is already installed.
6. `.gitignore` does not cover `*.sqlite-journal` or `*.photoslibrary/`. Fixtures are covered only when written under `.bursthunter-data/`.
7. Replace skeleton content in T5.1 and T6.3: `Welcome.tsx` (framework branding, docs link), `app/README.md` (remote logo, Laravel security contact), and the root `README.md` quick start (commands must run from `app/`, and plain `laravel` may be a different CLI).
8. Before M3, give the app crate the same `clippy::unwrap_used` / `expect_used` deny as `engine/src/lib.rs:1`.

### Limits

- A script that started `laravel dev` and the release binary, probed them and stopped them was denied by the permission classifier, so no server was started by this review. Listening sockets and live HTTP behaviour rest on the T0.5 record in `DECISIONS.md`. To confirm: start the server, run `lsof -nP -iTCP -sTCP:LISTEN`, and expect only `127.0.0.1:8000` and `127.0.0.1:5173`.
- No listener was present on ports 8000 or 5173 during the review.

### `scripts/verify.sh`, final 20 lines (exit 0)

```text

== app: frontend build
transforming...
✓ 646 modules transformed.
rendering chunks...
computing gzip size...
public/build/manifest.json                          1.78 kB │ gzip:   0.44 kB
public/build/assets/laravel-CCbr4B_e.svg            6.56 kB │ gzip:   2.20 kB
public/build/assets/sky-BTTfQZfb.webp             167.08 kB
public/build/assets/app-TTOXJd82.css                8.12 kB │ gzip:   2.60 kB
public/build/assets/jsx-runtime-BZi9cxqW.js         0.43 kB │ gzip:   0.30 kB
public/build/assets/Error-CNqFv-Dn.js               0.51 kB │ gzip:   0.30 kB
public/build/assets/rolldown-runtime-WkwZ5CU-.js    0.59 kB │ gzip:   0.36 kB
public/build/assets/Welcome-BG1WoHAR.js             1.54 kB │ gzip:   0.85 kB
public/build/assets/terrain-QwPJpEoY.js           165.37 kB │ gzip:  51.36 kB
public/build/assets/app-BNOKSKfM.js               344.82 kB │ gzip: 107.84 kB

✓ built in 195ms

verify OK
```

## M1: engine (reviewed 2026-12-02, HEAD b47be43)

Verdict: **FAIL**: one must-fix (crash recovery of undo on copy-based moves). No path found that destroys photo bytes.

| ID | Result | Evidence |
|---|---|---|
| F2 (engine) | PASS | `tests/scan.rs`: `skips_hidden_entries_review_folders_and_photos_libraries`, `symlinks_are_not_followed`; `an_unchanged_file_can_be_recognised_without_reading_it`. Job and progress UI not due |
| F3 | PASS | `tests/meta.rs`: `exif_time_with_offset_and_subseconds_beats_mtime`, `without_exif_the_mtime_is_used`, `unusable_exif_dates_fall_back_to_mtime` |
| F4 | PASS | `src/hash.rs:37-46` (8x8 gradient dHash); `perceptual_hashes_separate_scenes_at_the_prd_thresholds` |
| F5 | PASS | `blurred_scores_lower_than_sharp_for_every_sigma`, `clipping_means_below_5_or_above_250`; small photos are scaled up to 512px (recorded) |
| F6 | PASS, risk (fix 3) | `fixtures_are_grouped_and_picked_exactly_as_expected`, `different_content_is_never_grouped`; departures recorded in DECISIONS (near-blank hashes, first-shot comparison, burst merging) |
| F7 | PASS | `src/group.rs:235-268`; keeper may be up to 5% below the top raw quality if larger, score capped at 100 (recorded) |
| F9 (engine) | PASS | `apply_then_undo_leaves_every_file_byte_identical`; manifest written and synced before the first move (`src/apply/mod.rs:306-313`) |
| F10 (engine) | **FAIL** (interrupted undo) | normal and refusal cases pass (`undo_refuses_and_lists_every_conflict_before_moving_anything`, `undo_distrusts_the_manifest`); probe `undo_killed_while_copying_on_exfat` fails to recover (fix 1) |
| F11 (engine) | PASS | `the_cache_may_not_be_inside_the_library`, `the_longest_edge_becomes_400_and_the_shape_is_kept`, `the_cache_key_is_the_content_hash_and_existing_thumbnails_are_reused`. App data dir is T3.2 |
| S1 (engine) | PASS | `tests/heic.rs`, including `sips_converts_a_real_heic_keeping_capture_time_and_orientation`. Counting in the UI not due |
| S3 (engine) | PASS | `group::group` is pure; `thresholds_are_configurable`; fixtures regroup from serialised analyses. Settings UI not due |
| §4.1, §4.2, §4.3 | PASS | see safety rules; no network code in `engine/src`; no AI or paid API |
| §7 engine items, verify | PASS | `scripts/verify.sh` exit 0; 125 engine tests pass; 4 ignored (3 QA probes, and the exFAT/cross-device test, run separately: ok) |

### Safety rules

- Deletes: production removals are only `src/apply/fsops.rs:208,211` (hard-link move), `:241` (original after a verified copy), `:246` (own copy withdrawn), and `src/thumbs.rs:170` (own temp file). No path overwrites a file.
- `.photoslibrary`: scan, apply, undo, thumbnail cache and fixture writer refuse it by resolved path. One contrived gap (fix 5).
- Traversal and symlinks: `paths_that_could_reach_elsewhere_are_refused`, `symlinks_are_never_moved_or_followed`, `undo_does_not_follow_symlinks`.
- `unwrap()`/`expect()`: only in test code; denied by `src/lib.rs:1`; clippy clean. Decoder panics are contained (`src/analyze.rs:192`).
- 127.0.0.1: the engine opens no sockets; app sources unchanged apart from `Cargo.lock`.

### Fix list

1. **MUST. An undo killed mid-copy blocks the whole batch.** `src/apply/fsops.rs:222` copies straight into the final name, which during undo is the original photo path. Reproduced with a real `kill` on an exFAT image: original left at 0 bytes, review copy intact (83886080 bytes); retry: `a.jpg: something already exists at the destination`, and `b.jpg` is not restored either. A user could take the stub for the restored photo and empty the review folder. Contradicts `src/apply/mod.rs:8-9`. Fix: never expose a partial file at the original path (hidden temp name, then publish without replacing), or have undo recognise a stub that is a prefix of the review copy and move it aside; add a test.
2. Should (before T4.4). `apply` returns `manifest_path` only after all moves. If the app dies mid-apply there is no batch row and the engine cannot list batches. Add a callback after the manifest is written, or a batch listing. (code reading)
3. Should. Library-wide duplicates can be false. Probe `different_pictures_taken_days_apart`: 5 synthetic pictures of one backdrop with the subject moved, days apart, gave 1 group of 4 and 3 auto-rejects (12 text pages gave none). Burst merging (`src/group.rs:158-180`) can also put frames months apart, more than 4 bits from each other, under one keeper (code reading). Consider an aspect-ratio or second-hash check, or no pre-selected reject for non-identical duplicates.
4. Nice. Copy fallback (exFAT, other volume, likely SMB) loses creation date as well as xattrs (`src/apply/fsops.rs:228-232`); only xattrs are recorded. It syncs the new folder entry with plain `fsync` and not newly made parents before removing the original (`:237-241`). (code reading)
5. Nice. `src/apply/manifest.rs:121-125` accepts a batch folder named `X.photoslibrary`; probe `undo_with_a_batch_folder_named_like_a_photos_library` moved a file out of it. Needs a hand-made folder and manifest.

Probes: `engine/tests/qa_m1.rs` (ignored by default; `cargo test --test qa_m1 -- --ignored --nocapture --test-threads=1`). The benchmark was not re-run (low battery).

### `scripts/verify.sh`, final 20 lines (exit 0)

```text

== app: frontend build
transforming...
✓ 646 modules transformed.
rendering chunks...
computing gzip size...
public/build/manifest.json                          1.78 kB │ gzip:   0.44 kB
public/build/assets/laravel-CCbr4B_e.svg            6.56 kB │ gzip:   2.20 kB
public/build/assets/sky-BTTfQZfb.webp             167.08 kB
public/build/assets/app-TTOXJd82.css                8.12 kB │ gzip:   2.60 kB
public/build/assets/jsx-runtime-BZi9cxqW.js         0.43 kB │ gzip:   0.30 kB
public/build/assets/Error-CNqFv-Dn.js               0.51 kB │ gzip:   0.30 kB
public/build/assets/rolldown-runtime-WkwZ5CU-.js    0.59 kB │ gzip:   0.36 kB
public/build/assets/Welcome-BG1WoHAR.js             1.54 kB │ gzip:   0.85 kB
public/build/assets/terrain-QwPJpEoY.js           165.37 kB │ gzip:  51.36 kB
public/build/assets/app-BNOKSKfM.js               344.82 kB │ gzip: 107.84 kB

✓ built in 243ms

verify OK
```

## M2: Apple Photos source, engine side (reviewed 2026-12-02, HEAD 4f28a96)

Verdict: **PASS** (no must-fix). Everything about a real Photos library and real album scripts is **unverified** (fake libraries and a fake script runner only).

| ID | Result | Evidence |
|---|---|---|
| P1 (engine) | PASS | `Source::Photos` takes any path (`src/source.rs:27`); `what_is_not_a_readable_library_is_a_typed_error`. Default path and Home form not due |
| P2 | PASS on fakes, gap (fix 3) | `lists_photos_and_counts_what_is_local_in_both_schemas`, `reads_a_library_in_use_without_changing_it_and_removes_the_copy`, `the_database_is_never_copied_into_a_photos_library`, `an_unknown_schema_is_a_typed_error`; DECISIONS "Photos schema" marked unverified; BLOCKERS T2.1 |
| P3 (engine) | PASS | `the_largest_picture_among_the_derivatives_stands_in`, `a_raw_original_gives_way_to_its_derivative`, `hidden_trashed_and_missing_photos_are_not_analysed_and_derivatives_stand_in`. UI count not due |
| P4 (engine) | PASS | `a_database_we_may_not_read_is_a_permission_error`, `a_refused_copy_is_a_permission_error` (EPERM). Screen not due |
| P5 (engine) | PASS on fakes, risk (fix 2) | `builders_keep_the_script_constant_and_pass_data_as_arguments` (chunks 200/200/50), `apply_creates_both_albums_and_records_each_before_adding_to_it`, `a_refused_permission_is_its_own_error` |
| P6 (engine) | PASS on fakes | `no_script_can_delete_a_media_item`, `undo_removes_by_id_and_says_what_happened_to_each`, `undo_runs_nothing_for_a_record_without_our_name`; `scripts/delete_album.applescript` has one `delete`, on `album id`, after the prefix check |
| P7 (engine) | PASS | `a_photos_rescan_analyses_only_what_changed`, `a_changed_asset_has_a_new_modification_date` |
| T2.4, T2.5 | PASS | `folder_fixtures_group_as_expected_through_the_pipeline`, `fake_photos_fixtures_group_exactly_like_the_folder`; `docs/MANUAL_TESTS.md` exists (read, not run) |
| §4.1-4.3, §8 | PASS | see safety rules; schema detected, not assumed; chunks of 200; no network or AI code added in the engine |

### Safety rules

- `.photoslibrary`: only read. Removals in the new code are `src/photos_source/snapshot.rs:60,86`, both on our own copy in the cache. New QA test `a_whole_photos_scan_with_thumbnails_leaves_the_library_untouched` passes (content and mtimes equal, cache left empty).
- Copy: new 0700 folder, files 0600, only the copy opened, read-only (`schema.rs:57-60`); removed on success and error. Not on a killed process (fix 1).
- Injection: scripts are constants sent on stdin, data only as `argv`; `AssetId` and `AlbumId` are validated; SQL uses fixed names only.
- Path escape: `stored_locations_cannot_lead_out_of_the_library`, `originals_that_are_a_link_out_of_the_library_are_an_error`. `database/` is not contained (fix 3).
- No test sends anything to Photos. The only real `osascript` run is `osascript_hands_arguments_over_unchanged` (`runner.rs:157`), whose script addresses no application.
- `unwrap()`/`expect()`: test code only; denied by `src/lib.rs:2`; clippy clean. Engine opens no sockets.

### Fix list

1. Should (before T4.x). A process killed during `read` leaves `cache/photos-db-*` (a copy of the whole Photos database) for good: nothing sweeps it. Probe `a_database_copy_left_by_a_killed_process_is_swept` fails. Sweep stale folders on app start or before the next copy.
2. Should (T4.4, T5). With another library open in Photos, `apply` still creates albums there and reports every photo `not_found` (`photos_albums/mod.rs:264-302`; DECISIONS "Photos albums"). The caller must say so and keep the batch undoable; better, remove albums that received nothing. (code reading)
3. Nice. `database/` or `Photos.sqlite` may be a link out of the library and is followed (`snapshot.rs:75,129`), unlike `originals/`. Read-only. Probe `a_database_folder_that_links_out_of_the_library_is_refused` fails.
4. Nice. `engine/tests/photos_source.rs`, `the_fake_library_writer_only_creates_new_libraries_in_safe_places`, passes the real `$HOME/Pictures` to the writer; if the guard regressed, the test would write there. Use a fake home.
5. Nice. A HEIC original is chosen even when a JPEG derivative exists (`files.rs:76`); the backend must attach `Sips` to the Photos thumbnail cache, else such photos are only counted unsupported. (code reading)
6. Nice. Scripts set a 300 s timeout per Apple event but the process is killed after 330 s in total (`runner.rs:12`), so a slow 200-photo chunk can be cut off part way. (code reading)
7. Nice. `DECISIONS.md` still has the empty placeholder "Photos schema (filled by T2.1...)" above the real section. `MANUAL_TESTS.md` has no step proving the library files are unchanged after a read.

Probes: `engine/tests/qa_m2.rs` (`cargo test --test qa_m2 -- --ignored`; both fail today). After adding it: `cargo fmt --check` and `cargo clippy --all-targets -- -D warnings` clean.

### `scripts/verify.sh`, final 20 lines (exit 0; 196 tests passed, 2 ignored; run before `qa_m2.rs` was added)

```text

== app: frontend build
transforming...
✓ 646 modules transformed.
rendering chunks...
computing gzip size...
public/build/manifest.json                          1.78 kB │ gzip:   0.44 kB
public/build/assets/laravel-CCbr4B_e.svg            6.56 kB │ gzip:   2.20 kB
public/build/assets/sky-BTTfQZfb.webp             167.08 kB
public/build/assets/app-TTOXJd82.css                8.12 kB │ gzip:   2.60 kB
public/build/assets/jsx-runtime-BZi9cxqW.js         0.43 kB │ gzip:   0.30 kB
public/build/assets/Error-CNqFv-Dn.js               0.51 kB │ gzip:   0.30 kB
public/build/assets/rolldown-runtime-WkwZ5CU-.js    0.59 kB │ gzip:   0.36 kB
public/build/assets/Welcome-BG1WoHAR.js             1.54 kB │ gzip:   0.85 kB
public/build/assets/terrain-QwPJpEoY.js           165.37 kB │ gzip:  51.36 kB
public/build/assets/app-BNOKSKfM.js               344.82 kB │ gzip: 107.84 kB

✓ built in 293ms

verify OK
```

## M3-M4: app data layer, jobs and HTTP (reviewed 2026-12-02, HEAD dc9ea6b)

Verdict: **FAIL** (1 must-fix). No way was found to lose, overwrite or wrongly move a photo. All safety rules hold.

| ID | Result | Evidence |
|---|---|---|
| F1 | PASS | `a_folder_is_added_under_its_canonical_path`, `paths_that_are_not_usable_folders_are_refused`; live: re-add, data dir and its parent added no row (gap: fix 2) |
| F2 | PASS, edge in fix 1 | `scanning_a_folder_stores_its_photos_and_groups`, `scanning_again_changes_nothing_and_keeps_decisions`, `a_job_taken_up_after_a_crash_finishes_the_scan`; live 25 photos, 5 groups |
| F3-F7 (through the app) | PASS | same scan test on fixtures; `a_group_that_loses_a_photo_is_picked_again_and_others_are_left` |
| F8 (T5.2, glance) | PASS by reading, not browser-tested | `pages/Review.tsx:74-100` keys; `components/GroupCard.tsx:97,154-155` best ring, score, sharpness; no component tests |
| F9 (backend) | PASS | `apply_moves_the_rejects_and_undo_restores_every_byte`; live 15 moved, manifest written. "X photos, Y MB" screen not due (T5.3) |
| F10 | **FAIL** | restore and conflict refusal pass (`undo_refuses_when_something_is_in_the_way`; live byte-identical), but a removed batch folder blocks undo for good (fix 1) |
| F11 | PASS | `a_missing_thumbnail_is_made_again_in_the_cache_only`; live thumb 200 `image/jpeg` |
| F12 | PASS | `tests/images.rs` (tampered path, links, swapped root, encoded traversal); live: traversal URLs 404, symlink swapped over a photo 404 |
| P1 | PASS | `home_starts_empty_and_suggests_the_photos_library`, `a_photos_library_is_added_without_touching_it` |
| P2, P3, P7 (through the app) | PASS on fakes | `scanning_a_photos_library_only_reads_it`; real library unverified (BLOCKERS T2.1) |
| P4 | PASS so far | `a_forbidden_path_is_told_apart`; Retry in `AddLibraryForm.tsx:56-65`, `LibraryCard.tsx:89`. Full help screens are T5.3 |
| P5, P6 | PASS on fake runner | `tests/albums.rs`; `delete_album.applescript` deletes one album by id; limits in fixes 1 and 3 |
| S1 | PASS | `a_heic_photo_is_shown_as_its_jpeg_copy` |
| S2 | PASS | polling, recorded in DECISIONS "Progress transport"; `the_status_endpoint_shows_progress_while_a_scan_runs` |
| S3, S4 | PASS | `regrouping_uses_the_new_settings_without_the_files`, `home_lists_libraries_with_their_stats` |
| §6 routes and tables | PASS | `route:list` matches PRD plus `PATCH .../settings` and the framework's signed `/_workflow/resume` (unsigned: 403) |
| §7 | PASS (smoke, release run, docs not due) | `scripts/verify.sh` exit 0, tail below |

### Safety rules and attack results

- No deletes: `app/src` deletes rows only; photo moves go through `engine/src/apply` (no-replace rename). Nothing writes into `.photoslibrary`; Photos apply creates albums only.
- Loopback: live listener `127.0.0.1:8137` only. Foreign and missing `Host` got 400 on `/`, every state-changing route tried (add, apply, undo, settings, `_workflow/resume`) and both image routes.
- CSRF: all 7 state-changing app routes returned 419 with `Sec-Fetch-Site` absent, `cross-site`, `same-site` or `none` and no token. No `access-control-allow-origin` on a preflight; pages send `x-frame-options: SAMEORIGIN`.
- 8 parallel applies: one batch. 8 parallel undos: restored once, byte-identical. Apply raced with scan, settings and keep-all: one batch, undo byte-identical.
- Re-scan after apply kept all 15 moved rows. Overlapping parent and child libraries with opposite choices: one frame stayed, child left its group alone, parent undo byte-identical.
- Crash during apply, apply taken over, library unplugged: covered by `tests/batches.rs` only (no live kill).
- `unwrap()`/`expect()`: test code only; denied in both `lib.rs`; clippy clean.
- Photos: tests set `BURSTHUNTER_PHOTOS_AUTOMATION=false` (`testing.rs:28`, `tests_cannot_reach_the_real_photos_app`). The only real `osascript` run addresses no application (`runner.rs:171`).
- UI: `app.html`, CSS and built assets load nothing remote (system fonts; the only `fetch` is `/libraries/{id}/status`).
- Live checks used a temporary data dir and `DATABASE_URL`, automation off, generated fixtures. The repository database was not modified; the server on 8010 was left alone; own server and worker stopped.

### Fix list

1. **Must.** Remove or empty away the newest batch folder (how a user reclaims space) and its undo fails every time (`cannot use the manifest ... No such file`); every older batch is refused as "not the last", its rows stay marked moved, and a new file at a moved path is never analysed (live: row kept 68918 bytes, file had 177253). `actions/batches.rs:156-164`, `:697-724`. Needs an explicit "forget this batch" for a library that is reachable while the batch folder is gone (never automatic: the drive may be unplugged). The same way out is needed for a Photos batch whose album the user deleted (`:772-813`, DECISIONS limit; code reading). Probe `an_older_batch_can_be_undone_after_the_newest_review_folder_is_thrown_away`.
2. Nice. A `_bursthunter_review/<batch>` folder is accepted as a library, scanned and offered for review; apply is only refused once queued (`actions/libraries.rs:85-96`). Refuse at add. Probe `a_review_folder_is_not_added_as_a_library`.
3. Nice. Photos apply fills the review album before the keeper album and never checks that keepers still exist (`engine/src/photos_albums/mod.rs:276`): keepers deleted since the scan leave the rest of their group in the album to be deleted. (code reading)
4. Nice. An apply queued behind another library's long scan shows as stalled after 10 minutes, and the offered scan cancels it (`actions/scanning.rs:49-51`). Safe, misleading. (code reading)
5. Nice. The local, untracked `app/.env` sets `DATABASE_URL`, so `BURSTHUNTER_DATA_DIR` alone moves locks and thumbnails but not the database. Remove that line.

Probes: `app/tests/qa_m4.rs` (`cargo test --test qa_m4 -- --ignored`; both fail today).

### Limits

- A live run of the release binary was **not done**: the command (`env -i ... SERVER_HOST=0.0.0.0 target/release/app`, temporary data dir) was denied by the permission classifier and not retried. `cargo build --release` succeeds; release data-dir behaviour rests on `tests/data_dir.rs` (a debug-built test with the release environment).
- No real Photos library or script; no browser test of the UI.

### `scripts/verify.sh`, final 20 lines (exit 0; 291 passed, 4 ignored, including the 2 new probes)

```text

== app: types

== app: frontend build
transforming...
✓ 578 modules transformed.
rendering chunks...
computing gzip size...
public/build/manifest.json                     1.48 kB │ gzip:   0.35 kB
public/build/assets/app-CsN6LCh4.css          24.26 kB │ gzip:   5.28 kB
public/build/assets/Error-DuK4xAOQ.js          0.56 kB │ gzip:   0.33 kB
public/build/assets/jsx-runtime-C-p7Bv-V.js    1.11 kB │ gzip:   0.57 kB
public/build/assets/format-C5HxU_dE.js         1.18 kB │ gzip:   0.71 kB
public/build/assets/Home-DRb57B4R.js          10.35 kB │ gzip:   3.34 kB
public/build/assets/Review-Dg7tzDRG.js        13.52 kB │ gzip:   4.92 kB
public/build/assets/app-CUMK82ca.js          345.49 kB │ gzip: 108.10 kB

✓ built in 1.02s

verify OK
```

## M5: UI (reviewed 2026-12-02, HEAD 1b4526e)

Verdict: **FAIL**: one must-fix. The screen and the Apply confirmation can be out of date, and Apply then moves photos the user saw as kept. Undo restored them byte-identical; nothing was deleted.

| ID | Result | Evidence |
|---|---|---|
| F1 | PASS | browser: relative path, missing path and a file each refused with their own message; added library listed on Home |
| F2 (UI) | PASS | browser: add, scan, "Review 5 groups" appears without a manual reload; `the_status_endpoint_shows_progress_while_a_scan_runs`. The progress bar itself was not seen (fixtures scan too fast) |
| F7 | PASS | browser: initial DOM marks equal the database for all 5 groups, one `keep` each |
| F8 | **FAIL** (fix 1) | keys `← → 1 5 9 k x Enter`, click toggle, rapid bursts and 45 keys across 3 pages: DOM = database. Keys behind the confirm dialog and lightbox change nothing. But after browser Back, Review showed all 25 `keep` while the database had 15 `reject` |
| F9 | PASS, confirmation **wrong when stale** (fix 1) | "Moved 11 photos (1.1 MB) to _bursthunter_review. Nothing was deleted."; "Up to 16 photos" plus skipped-group warning; manifest has from, to, size |
| F10 | PASS | undo: 25 SHA-256 sums identical; a file in the way: nothing moved, listed, left intact |
| P1 | PASS | "Apple Photos" form next to "Folder" (fake library only; the default path was never submitted) |
| P3 (UI) | PASS | "1 photo not downloaded from iCloud, so not checked." |
| P4 | PASS | add refused (folder, Photos) and scan refused (Photos): help screen with Retry; Retry succeeded after `chmod` back |
| P5 | PASS on fakes | confirm copy names albums, Automation prompt and open library; automation off: "Nothing was added to an album", no row marked moved; `not_authorized` screen rendered from a row set in the temp database; fake library byte-identical afterwards |
| P6 | PASS on fakes (copy) | "Remove albums" dialog and applied headline rendered from rows set in the temp database; behaviour: `tests/albums.rs`. Real Photos unverified |
| S1 | PASS | `a_heic_photo_is_shown_as_its_jpeg_copy`; no UI browser check |
| S2 | PASS | polling; apply and undo results appeared without reload |
| S3 | PASS | browser: Regroup 0/0 gave 4 groups, 2/10 gave 5 |
| S4 | PASS, stale after Back (fix 1) | Home shows photos, groups, rejects pending, reclaimable |
| §4.1 | PASS | checksums above; `forget` left the file list unchanged; no new delete of user files in `app/src` (row deletes and the key temp file only) |
| §4.2 | PASS | no browser request left `127.0.0.1:8137` (external DNS blocked and all requests recorded); built assets load nothing remote; only own listener `127.0.0.1:8137`; foreign `Host` 400 |
| §4.3-§4.5 | PASS | no new dependency of that kind; scans, apply and undo stayed in queue jobs |
| Traversal, `unwrap()` | PASS | `..%2f` and `../` probes 404; `tests/images.rs`, `tests/security.rs`; clippy deny, verify OK |
| SQLite lock fix | PASS | all 10 transaction sites call `take_write_lock` first; `a_decision_waits_while_another_process_is_writing`; no "locked" in the live server log, `failed_jobs` empty |
| Screenshots | PASS | 4 PNGs: generated fixtures, `/private/tmp/...` and `/Users/you/...` paths only, no text or EXIF chunks |

### Fix list

1. **Must. Stale pages drive Apply.** `ConfirmAction.tsx:60-66` posts nothing about what the dialog showed, and `library_batches.rs` applies whatever the database holds. Reproduced: (a) Home, Review, press `x` in every group, browser Back: dialog "2 photos (213 KB)", batch moved **15**; (b) two tabs: tab A shows 2 rejects, tab B rejects more, A confirms "2 photos": **15** moved; (c) Back twice: Review shows every photo kept, database has 15 rejects; (d) rarer, fault injected through the browser debugger: reply to a decision lost after commit and the reload also fails: page keeps showing `keep`, says "could not be saved, so it was undone", database has `reject`, Apply stays enabled. Suggested: send a fingerprint of the rejected photo ids shown (a count alone misses swaps) and refuse the apply if it differs; reload props on history restore and tab focus; after a failed save, block Apply until a reload succeeds and do not claim "undone".
2. Nice. After "Forget this batch", Home says "Undone. Everything still in the review folder is back where it was." about an **older** batch, right after 11 photos were given up on (`handlers/libraries.rs`, `last_batch` by `updated_at`). Date the headline or hide it.
3. Nice. The save-failure message is cleared by the next decision key (`useDecisions.ts:130`), so fast reviewers can miss that queued decisions were dropped.
4. Nice. After "That was the last group" the footer keeps that text and hides "Saving…" until the user moves (`Review.tsx:231`).
5. Nice (code reading). `Enter` on a focused `<summary>` is taken as "next group" (`Review.tsx:97`); Caps Lock `K`/`X` do nothing.

### Limits

- Headless Chrome on a debug build, temporary `BURSTHUNTER_DATA_DIR` and `DATABASE_URL`, automation off, generated fixtures. Repository database unchanged; the server on 8010 was left alone; own server, worker and browser stopped. Browser scripts were temporary and not committed.
- No real Photos library or script. Pagination used extra groups inserted into the temporary database. No frontend component tests exist.

### `scripts/verify.sh`, final 20 lines (exit 0; 303 passed, 2 ignored)

```text

== app: types

== app: frontend build
transforming...
✓ 589 modules transformed.
rendering chunks...
computing gzip size...
public/build/manifest.json                        1.52 kB │ gzip:   0.35 kB
public/build/assets/app-DS2kFqq4.css             28.01 kB │ gzip:   5.95 kB
public/build/assets/Error-BVjmtDmb.js             0.60 kB │ gzip:   0.34 kB
public/build/assets/styles-DLDwv2Mj.js            1.78 kB │ gzip:   0.84 kB
public/build/assets/Home-DDwoDVjC.js              9.88 kB │ gzip:   3.12 kB
public/build/assets/Review-DYBaYc6A.js           15.85 kB │ gzip:   5.63 kB
public/build/assets/usePendingPage-GZBrEO2p.js   17.94 kB │ gzip:   5.94 kB
public/build/assets/app-Dpt6DmpR.js             345.49 kB │ gzip: 108.10 kB

✓ built in 685ms

verify OK
```

## T6.1: end-to-end smoke test (2026-12-02, HEAD 7ad6a47 plus `scripts/smoke.sh`)

- `scripts/smoke.sh` passed twice in full (system bash 3.2, then bash 5.3), headless Chrome included; a third run stopped with SIGTERM exited 143 and left no server, worker or temporary folder. `scripts/verify.sh`: exit 0, 307 passed, 2 ignored.
- Covers add, scan, review JSON against `expected.json`, image bytes, Home and Review rendering, refused stale apply, apply, manifest, undo with SHA-256, mtime and size of every file, loopback-only listener, temporary database only. No product bug found.
- Not covered: release build (T6.2), Apple Photos, keyboard and clicks. The browser rendering is skipped, with a `SKIP` line, where no Chrome is found.
- For T6.4, seen in `app serve --help` only, not run: `serve --host <ADDRESS>` replaces the configured `127.0.0.1`. The `Host` check would not stop a network client that sends `Host: 127.0.0.1` (PRD §4.2).
