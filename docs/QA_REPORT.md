# QA report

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
