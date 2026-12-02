# Decisions

## Tool versions
Recorded by T0.1 (2026-12-02), macOS 26.6.2 (25G83), arm64.

| Tool | Version |
|---|---|
| rustc | 1.100.1 (20ddd0171 2026-11-25), stable; updated from 1.98.1 |
| cargo | 1.100.1 (3acc79c0c 2026-11-05) |
| rustup | 1.29.1 (self-update to 1.29.3 failed on a missing `rustup-init` file; not needed) |
| node / npm | v20.20.0 / 10.8.2 |
| git | 2.52.0 |
| sqlite3 | 3.51.0 |
| sips | 316 (osascript present) |
| Laravel CLI | 0.3.0 |

## Laravel CLI path
`~/.laravel/bin/laravel` (0.3.0; `laravel new --help` lists `--rust`). Always call it by this absolute path.

- The `laravel` on PATH is Laravel Herd's (`~/Library/Application Support/Herd/bin/laravel`) and has no `--rust`. Herd was not modified.
- Installed with the official script from `https://laravel.com/install.sh` (redirects to the `laravel/cli-releases` v0.3.0 release; script SHA-256 `f408c2f34aa328c665606972a729055858af340f3fb6d55c670dadaa928b2c1a`). Reviewed before running; no sudo.
- Run with `LARAVEL_CLI_NO_MODIFY_PATH=1`, so no shell profile was edited and Herd's command is not shadowed. It wrote only `~/.laravel/bin/laravel` and `~/.config/laravel-cli/laravel-cli-receipt.json`.
- `scripts/preflight.sh` now checks `~/.laravel/bin/laravel` first and handles PATH entries containing spaces. It saves the resolved path to `.bursthunter-data/laravel-cli-path` (gitignored).

## Docs location
`~/.cargo/registry/src/index.crates.io-1949cf8c6b5b557f/laravel-rust-0.1.4/docs` (laravel-rust 0.1.4, matches `app/Cargo.lock`). Start at `documentation.md`.

- Re-locate after any upgrade: run `.agents/skills/writing-laravel-rust-apps/scripts/docs-path.sh` from `app/`.
- Agent guidance: `app/AGENTS.md` (`app/CLAUDE.md` imports it) and 7 skills under `app/.agents/skills/`.

## App skeleton (T0.3)
Created with `~/.laravel/bin/laravel new app --rust` (stdin closed). The CLI lists no Rust-specific options, so nothing optional (auth, teams, cloud) was chosen. No nested git repo was created.

| Part | Version / default |
|---|---|
| laravel-rust | 0.1.4 (axum 0.8.9, sqlx 0.9.1, tokio 1.54.1); edition 2024, `rust-version = 1.99` |
| Cargo features | as created: `database-postgres`, `redis`, `sqs` (changed in T0.4, see Database) |
| Frontend | Inertia 3.8.0, React 19.3.0, TypeScript 5.9.3, Tailwind 4.3.3, Vite Plus 1.8.0 |
| Shipped extras | auth, `User`, demo API and channel removed after M0 QA (see Skeleton cleanup). PRD has no login: add no auth routes |

- `package.json` asks for Node `^22.18.0 || ^24.11.0 || >=26.0.0`; this machine's default is v20.20.0. `npm run types:check` and `npm run build` pass on it anyway. `vp dev` and `vp check` are untested on 20.
- The skeleton's shared Cargo `build-dir` (`~/.cargo/build/laravel-rust`) is removed from `app/.cargo/config.toml`, as `development.md` allows. With it, two checkouts of this app shared artifacts: after a temporary copy was deleted, this repo reused its test binary, which still pointed at the copy (`unable to open database file`). Builds now stay in `app/target/`.
- SQLite files are ignored by the root `.gitignore`, not `app/.gitignore`.

## Database
SQLite, `bursthunter.sqlite` in the data directory (see "App data directory"; `.bursthunter-data/` in debug builds).

Set up in T0.4, following the bundled `database.md`:
- `app/Cargo.toml` features: `database-sqlite` only. `database-postgres`, `redis` and `sqs` are gone (each is only needed for its own driver). `opentelemetry` is not enabled.
- `app/src/config/database.rs` defaults to the `sqlite` connection on that file, built from SQLx options so any path works. `DB_CONNECTION` and `DATABASE_URL` still override it.
- Session, cache and queue use the `database` drivers, set in `.env` / `.env.example`.
- Tests use an in-memory database each (override in `src/testing.rs`), never the real data directory. File copies were flaky: laravel-rust 0.1.4 releases a copy's slot before the last test's connection has closed, and the next test's claim then fails at once with "database is locked". Tests that need a real file use `testing::create_on_a_database_file` and run `migrate`.
- Fresh clone, no hand editing: in `app/`, run `npm ci && npm run build`, `laravel key:generate` (creates `.env` from `.env.example`), then `laravel migrate`.
- Run the app and its commands from `app/`: `.env` and the relative paths depend on it.

## Loopback binding (T0.5)
- App server (dev and release): `app/src/config/server.rs` sets the host to `127.0.0.1` in code, so `SERVER_HOST` and Laravel Cloud's `::` default are ignored (`tests/server.rs`). The framework already defaults to `127.0.0.1:8000`; `SERVER_PORT` still changes the port. The framework's `serve --host` would still override it, so `main` refuses any non-loopback `--host` (see "Release build (T6.2)").
- Vite dev server: `server.host` in `app/vite.config.ts` is `127.0.0.1` (was `localhost`).
- Reverb is not enabled. If it ever is, it defaults to `0.0.0.0`: bind it to `127.0.0.1` the same way.
- Node: `scripts/node-env.sh` prepends an already-installed Node that satisfies `package.json` engines (here v24.22.2 from Herd's nvm) to PATH for that process only. `verify.sh` and `smoke.sh` source it. Dev server, from `app/`: `../scripts/node-env.sh ~/.laravel/bin/laravel dev`.
- Result (2026-12-02): `laravel dev` gave `GET http://127.0.0.1:8000` status 200. Its only listeners were `127.0.0.1:8000` (app) and `127.0.0.1:5173` (Vite). The `cargo build --release` binary also gave 200, listening only on `127.0.0.1:8000`. All processes were stopped.

## Engine crate (T0.6)
`engine/` (`bursthunter-engine`) is a standalone, framework-free library; the app is not a workspace, so it is a path dependency (`../engine`) with its own `Cargo.lock` and `target/`. Non-test builds deny `clippy::unwrap_used` and `clippy::expect_used` (attribute in `lib.rs`).

## Fixtures (T1.1)
`cargo run --manifest-path engine/Cargo.toml --example make_fixtures -- .bursthunter-data/fixtures/default`. Tests call `bursthunter_engine::fixtures::generate` (feature `fixtures`, always on for the engine's tests and examples; the app can enable it in its `[dev-dependencies]`). Only `serde_json` is still optional under that feature.

25 photos, 960x720 unless noted, 5 groups and 5 singles. `expected.json` is the `fixtures::Expected` type.

| Set | `kind` | Time from | Content | `best` |
|---|---|---|---|---|
| `burst_a`, `burst_b`, `burst_c` | burst | EXIF, mtime, EXIF | 5 frames 0.5 s apart: sharp + Gaussian σ 1-4, sharp one at a different position in each | `sharp` |
| `exposure` | burst | EXIF | own scene, 2 frames 0.5 s apart: `over_exposed` (first) and `normal`. Kept out of the bursts so they stay 5 | `normal` |
| `duplicates` | duplicate | mtime, days apart | one group of 3: `original`, byte-identical `exact_copy` (together the "2 exact duplicates"), `resized` (640x480, JPEG q70) | `original` |
| `singles` (5) | none | EXIF and mtime; jpg, png, webp, jpeg, JPG | `single_1` is 2.5 s after burst A; `single_2`/`single_3` are 1 s apart with different content | |

- Ties (the exact copy) break by earlier capture time, then smaller `rel_path` (T1.5).
- EXIF files carry `DateTimeOriginal`, `SubSecTimeOriginal` and `OffsetTimeOriginal=+00:00`; their mtimes are deliberately wrong. EXIF files are all on 2026-03-14, mtime files at least two days later. Naive EXIF (no offset) is not covered: T1.3 unit-tests it.
- Validated with 8x8 gradient dHash, on full and 512px images: at most 3 bits apart within a scene, at least 20 across scenes. Thresholds 10 and 4 assume 64 bits, so T1.4 should use 8x8.
- With plain Laplacian variance at 512px, the resized duplicate scores about 0.65 and the over-exposed frame about 0.7 of the best (Triangle, CatmullRom, Lanczos3). About 20% of the over-exposed pixels clip, under 1% elsewhere.
- The generator writes only into a missing, empty or self-marked (`.bursthunter-fixtures`) directory, never overwrites a differing file, and refuses `~/Pictures` and `*.photoslibrary`. T2.2's fake library therefore needs its own writer.

## Capture time (T1.3)
- `meta::read` returns every capture time as an absolute instant (Unix epoch, ms), so EXIF, mtime and Apple Photos dates (Core Data seconds since 2001 UTC: add 978307200 s) compare directly.
- EXIF with a valid `OffsetTimeOriginal` uses it. Without one, the wall-clock time is read in the machine's local zone (`jiff`, system zone; daylight-saving gaps and folds resolved per RFC 5545). Reading it as UTC would shift it hours away from mtimes and Photos dates. Photos taken in another zone without an offset tag shift as a whole, so burst gaps are unaffected.
- Blank, zeroed, impossible or pre-1900 `DateTimeOriginal` falls back to mtime. No other EXIF date tag is used.
- Width and height are as displayed (EXIF orientation applied). Decoders do not rotate: T1.4 and T1.6 must apply `PhotoMeta::orientation`.

## Analysis (T1.4)
- `analyze::analyze_batch` returns one outcome per path, in input order; an `Analysis` is plain serde data. Re-scan: skip files whose `FileEntry::stamp()` equals the stored `Analysis::stamp`.
- Measured on upright grayscale with a 512px longest edge (Triangle). Smaller photos are scaled **up** to it: measured at its own size, a 400px copy of a fixture scored 2.2x its original.
- `phash`: 8x8 gradient dHash, 16 hex digits. `content_hash`: SHA-256 of the file, 64 hex digits (thumbnail key).
- `exposure_penalty` is the share (0.0 to 1.0) of pixels below 5 or above 250; `sharpness` is stored unpenalised. T1.5 combines them.
- Limits (`analyze::Options`): 250 MP, 65535 px per side, 512 MiB per file; at most 8 photos decoded at once. 32 synthetic 48 MP JPEGs on this Mac: 0.7 s, 1.9 GB peak memory.

## Grouping and picking (T1.5)
`group::group(&[Candidate], &Settings)` is pure: regroup (S3) uses stored analysis only. Each photo is in at most one group; singletons are not returned. Photos are taken in order of capture time, then `rel_path`.
- **Burst:** at most `burst_gap_secs` after the burst's latest shot, and within `similar_threshold` of its **first** shot (no drift in a slowly changing series). Interleaved bursts stay open side by side.
- **Burst wins over duplicate:** bursts whose first shots are within `duplicate_threshold` merge; a lone photo within it of any burst shot joins that burst (kind `burst`) and pulls in nothing further.
- **Duplicates:** the other photos are compared with the first photo of each duplicate group only (no transitive chains).
- **Departure from F6:** a hash with fewer than 4 set or unset bits (blank or evenly graded picture) matches library-wide only if the SHA-256 is equal, so unrelated black or white frames are not rejected as duplicates. Bursts use the normal rule.
- **Quality:** `sharpness * (1 - exposure_penalty)`. **Keeper:** among members within 5% of the highest quality, most pixels, then higher quality, earlier capture, smaller `rel_path`.
- **Score:** `min(100, 100 * quality / keeper's quality)`, so the keeper always has the highest score (F7); a smaller near-equal picture can also show 100. All 100 if the keeper's quality is 0.
- 20,000 synthetic candidates group in about 0.2 s, 0.5 s when nothing matches (test build, this Mac). The comparison is quadratic at worst.

## Host header allowlist (M0 QA)
- `ensure_loopback_host` (`app/src/http/middleware/loopback_host.rs`) is prepended to the global middleware: any `Host` other than `127.0.0.1`, `localhost` or `[::1]`, with an optional port, or a missing one, gets `400`. It guards against DNS rebinding.
- The framework's `TrustHosts` is removed: it checks nothing in `local`/`testing`, and in production would refuse `localhost`.
- No `.health("/up")`: the framework answers health checks before any middleware. Do not add it back. Smoke tests should poll `/`.
- Only framework path outside the check: `/_laravel/reload` (debug mode only), an event stream that sends a random boot ID, no app data.
- Checked live with `laravel dev`: good hosts 200; foreign and missing hosts 400; Vite assets 200 on `127.0.0.1:5173`, and Vite itself answers a foreign host with 403.

## Skeleton cleanup (M0 QA)
- Removed: `/api/version` with `routes/api.rs` and its test; `/broadcasting/auth` with `routes/channels.rs`; the auth guard, `User` model and seeders; `example_middleware`; the Sentry section (`config/services.rs`).
- `config/cors.rs` stays and allows nothing: the framework's default opens `api/*` to any origin.
- The first migration keeps its `create_users_table` name (existing databases record it) but now creates only `sessions`. A database made earlier keeps an unused `users` table.
- CSRF protection is the `web` group default, tested in `app/tests/security.rs`.
- Left in place: the example event/listener, the `inspire` command, and the framework's own signed `/_workflow/resume` route.
- The app crate denies `clippy::unwrap_used` / `expect_used` outside tests (`lib.rs`, `main.rs`). No `allow` was needed.

## Deferred from M0 QA
- `APP_DEBUG=true` in `app/.env.example`: resolved in T3.2, release builds do not read `.env`.
- Skeleton `Welcome.tsx` and its assets: replace in T5.1.
- Skeleton `app/README.md` and the root `README.md` quick start: T6.3.

## Local only (PRD principle 2)
- Removed the fonts.bunny.net stylesheet from `resources/views/app.html`; the CSS falls back to system fonts.
- Removed the OTLP/Sentry examples and cloud service keys from `.env.example`; mail and SMS use `log`.
- Deleted the skeleton's `app/.github/workflows/ci.yml` (inert in a subfolder, and assumed PostgreSQL).

## App data model (T3.1)
Models in `app/src/models/` (`Library`, `Photo`, `Group`, `Batch`, each with a factory). The CLI only generates migrations (`make:migration`); models are written by hand as `models.md` shows.

- `photos` is unique on `(library_id, source_key)`: `Item::key`. `libraries.path` is unique; store it canonical.
- Names that differ from PRD §6: `mtime_nanos`, `captured_at_ms`. `score` is null outside a group.
- Scan writes go through the fill struct `ScannedPhoto::new(&item, &analysis)`, which leaves group, score, decision and batch alone. `Photo::change_stamp()` rebuilds the engine's `ChangeStamp` for a re-scan and `Photo::analysis()` its `Analysis` for regrouping. The asset's capture date is not stored twice: it is `captured_at_ms` when `time_source` is `asset`.
- Library counts: `not_downloaded_count`, `hidden_count`, `unsupported_count`, `problem_count` (T4.1: unreadable entries plus failed photos other than unsupported ones).
- Batches: `status` is `applying` (insert before the first move or album), `applied`, `partial` (apply or undo incomplete; still undoable) or `undone` (with `undone_at`). Folder: `manifest_path`. Photos: `albums`, JSON of the engine's `CreatedAlbum`; call `Batch::record_album` before adding to it (the engine's `record` callback is synchronous: T4.4 bridges it).
- Cascades: deleting a library removes its photos, groups and batches. Deleting a group, batch or best photo only nulls the references (regrouping must also reset `decision` and `score`). No model has delete hooks: rows never touch files.
- SQLite: every connection sets `busy_timeout = 15000` and `journal_mode = WAL` (`database.md`, "Driver options"; `initialize`). Foreign keys are on by SQLx's default. `synchronous` stays at FULL so a recorded batch survives a power cut.
- A transaction that reads and then writes fails with `SQLITE_BUSY` at once, whatever the timeout, and `db::transaction_with_attempts` retries without a pause. Use it, and call `actions::take_write_lock` first in the closure (`tests/contention.rs`).
- `app/Cargo.toml` builds the engine and its decoder crates with `opt-level = 2` in dev (not timed).

## App data directory (T3.2)
`app/src/config/data.rs`: section `DataDir`, set in `with_config`. Typed paths: `database()`, `thumbs(library_id)` (also holds HEIC conversions: the engine writes them into the `ThumbCache`), `photos_db_cache()`, `app_key_file()`.

- Location: `BURSTHUNTER_DATA_DIR` if set (relative to the base path); else debug build `../.bursthunter-data`; else macOS `~/Library/Application Support/BurstHunter`, others `$XDG_DATA_HOME/bursthunter` or `~/.local/share/bursthunter`. The build profile decides, not `APP_ENV`.
- Directories are 0700. A folder named by the variable is used only if new, empty or marked `.bursthunter-data-dir`, so nobody's folder gets its permissions changed. Anything leading into a `*.photoslibrary` is refused (new engine `scan::leads_into_photos_library`).
- `APP_KEY`: if the environment has none, it is generated once into `app.key` (0600) in the data directory.
- Release builds read **no `.env`**, only process variables (`app/src/release.rs`), so a developer's `.env` cannot turn on debug or point them at the repository. Unset means `APP_ENV=production`, `APP_DEBUG=false`; sessions and cache default to `database`.
- Release migrations: before `serve` (also the bare binary) and `queue:work`, `main` runs the binary's own `migrate --force` in a child process under a lock on `migrate.lock`. The framework has no public in-process migrator. Debug builds still use `laravel migrate`.
- The app calls `photos_source::sweep` when it boots (M2 QA 1).
- Tests use `app/storage/app/.bursthunter-data` (`src/testing.rs`).
- Checked with the release binary and a temporary `HOME`: fresh start migrated, `GET /` 200, only `127.0.0.1` listened.
- A release run starts from `app/` (`public/`, `resources/views/`): see "Release build (T6.2)".

## Release build (T6.2)
From a fresh clone, no `.env` and no other setup (Node as in `package.json` engines; here through `scripts/node-env.sh`):

```shell
cd app
npm ci && npm run build
cargo run --release                      # http://127.0.0.1:8000
cargo run --release -- --port 9000       # another port (or SERVER_PORT=9000)
```

**What "one binary" means here:** one executable, `app/target/release/app`, holds all Rust code, the engine, SQLite and the migrations; it links only macOS system libraries. It is **not** self-contained: it reads `public/` (with `public/build/`) and `resources/views/` from disk. This is what the bundled docs say for an application (`deployment.md` "What goes on the server", `views.md` "Reloading and deploying views"). `laravel::embed!` is documented only for packages (namespaced views, assets under `/vendor/`), and the `vite()` helper reads its manifest from `public/`, so nothing was embedded.
- To run it elsewhere: copy `app`, `public/` and `resources/views/` into one folder and start it there, or set `APP_BASE_PATH` to that folder. Both checked: `/` and all built assets 200. `storage/` was not needed for that.
- Started anywhere else without `APP_BASE_PATH`, it starts but `/` is 500 (log: ``the view `app` doesn't exist``).
- Do not leave `app/public/hot` (Vite dev server) behind: the page would load its assets from there.

| Measured 2026-12-02, Apple M5, 32 GB, on battery | |
|---|---|
| Binary size | 47,013,456 bytes (44.8 MiB), not stripped by any extra profile setting |
| `public/` + `resources/views/` | about 440 KB |
| Start to first `GET /` 200, new data directory (key and migrations) | median 31 ms (28-34, n=7) |
| Same, existing data directory | median 16 ms (15-18, n=7) |
| First launch of a newly copied binary | 464 ms (one sample; probably macOS checking a new executable) |
| Fresh clone: `npm ci && npm run build` / `cargo run --release` to first 200 | 4 s / 86 s (npm and Cargo download caches warm) |

- Checked on a fresh clone with a temporary `HOME` and `cargo run --release -- --port <free>`: data directory 0700 and `app.key` 0600 created, migrated, `GET /` and assets 200, only `127.0.0.1` listened, worker started and a fixture scan finished (25 of 25), `/_laravel/reload` 404 (debug off), foreign `Host` 400, cookies without `Secure` (they work over plain HTTP), server and worker gone after SIGTERM.
- `APP_DEBUG` is off in release builds ("Deferred from M0 QA"): they read no `.env` (test `a_release_build_sets_itself_up_on_a_fresh_machine`). `.env.example` keeps `true` for development.
- **`--host`:** `main` refuses, before anything else, any `--host` that is not a loopback IP address or `localhost` (`app/src/command_line.rs`), in debug and release builds: a LAN client could otherwise send `Host: 127.0.0.1`. Tests in `app/tests/server.rs`; none binds a non-loopback address.
- Fixed: `app --port 9000` (no command) was read as a command named `9000`, so a release build neither migrated nor started a worker. `command_line::command` now follows the framework: no command, or an option first, means `serve`.

## Scan jobs (T4.1)
Jobs `ScanLibrary` and `RegroupLibrary` (`app/src/jobs/libraries.rs`); logic in `app/src/actions/{scanning,grouping}.rs`. Routes call `start_scan` / `start_regroup`, which return false if the library is already queued or being worked on.

- One at a time per library: an OS lock on `library-<id>.lock` in the data directory (freed by a crash), plus a one-statement claim of the status.
- Crash: the queue takes the job up again after about a minute (`tries = 3`, then status `error`). A busy library with a free lock and untouched for 10 minutes is `is_stalled` and may be started again; a duplicate job only re-scans.
- Timeouts: 24 h (scan), 1 h (regroup). The worker's heartbeat keeps a running job reserved, so it is not run twice. The engine cannot be cancelled: its blocking thread keeps the lock until it ends.
- Failures set `status = error`, `error` (message for the user) and the new `libraries.error_kind` (`permission_denied` is PRD P4).
- Progress: saved every 20 analysed photos and at the end; `progress_total` counts only new or changed ones.
- Re-scan decisions: a group with exactly the same photos as before keeps its decisions; any other group gets the automatic pick. A photo whose content changed loses its decision.
- Moved photos (`moved_batch_id`) keep their row, group, score and decision; what stays behind in their group remains there unless it joins a new group. So a group can have a single photo left: review should list groups with two or more unmoved photos.
- Sips, when present, is attached to the thumbnail cache of both source kinds.

## Queue worker (T4.1)
- Serving (`cargo run`, the release binary) starts a child `queue:work --sleep=1` (`app/src/worker.rs`). It holds a pipe to the server and exits when the server is gone, even if killed. It is not restarted if it dies by itself.
- `laravel dev` / `npm run dev` run their own worker (`development.md`, `queues.md`); `package.json` `dev:server` sets `BURSTHUNTER_WORKER=false`. Not checked live under `laravel dev`; a second worker would be harmless.
- Checked with the release binary and a temporary `HOME`: the worker started, and was gone after both SIGTERM and SIGKILL of the server.

## Routes (T4.2)
Handlers in `app/src/http/handlers/`, one module per resource; page props are typed for the frontend in `app/resources/js/types/index.ts` (which also lists the requests and error keys). Settings are `PATCH /libraries/{library}/settings` (not in the PRD table).

- Adding (`actions/libraries.rs`): absolute path (no `~`), canonical, a readable folder, unique by path and file identity. Folder kind refuses anything in a `*.photoslibrary`; Photos kind needs a readable `database/Photos.sqlite` (opened, not read). A permission error sets `errors.permission_denied` besides `errors.path` (P4).
- A library that contains, or is inside, the app data directory is refused. So in a debug build, fixtures under `.bursthunter-data/` cannot be added unless `BURSTHUNTER_DATA_DIR` points elsewhere (a sibling folder works).
- Decisions apply only to photos in a group and not moved, so apply never takes anything review did not offer. `reject_others` without `keeper_id` keeps the only photo marked keep, else the best shot. Keys 1 to 9 send `keeper_id`.
- Settings: refused while the library is busy; a library with no photos is saved without a regroup.
- Review pages hold 20 groups with two or more unmoved photos, ordered by group id.
- Smoke test, JSON review: `GET /libraries/{id}/review` with `X-Inertia: true` answers `409` with an `x-inertia-version` header; repeat with `X-Inertia-Version: <that>` for the page as JSON (`props.groups`, `props.library`). `GET /` the same way lists library ids. Other JSON: `/libraries/{id}/status`.
- Smoke test, POST/PATCH: send `Sec-Fetch-Site: same-origin` (or the `XSRF-TOKEN` cookie back as `X-XSRF-TOKEN`), else `419`. `Accept: application/json` turns validation failures into `422`; success is `302`.
- A `DATABASE_URL` in a local `app/.env` wins over `BURSTHUNTER_DATA_DIR` for the database: scripts that need their own data should set both. This machine's `.env` no longer has the line.

## Image serving (T4.3)
`GET /photos/{photo}/thumb` and `/full` (`app/src/routes/images.rs`) are outside the `web` group: no session per image; the loopback Host check still applies.

- `engine/src/serve.rs` opens files: canonical root, then one name at a time with `O_NOFOLLOW` (so links inside the library are refused too), and only regular files. Folder libraries: nothing hidden, in a review folder or in a `*.photoslibrary`. Photos libraries: only `originals/` and `resources/derivatives/`. Name and content must both be a photo's; the content sets the type. The open file is what is streamed.
- Cached JPEGs are opened the same way below the data directory; the file name comes from the parsed content hash.
- Missing thumbnails and HEIC copies are made in the request (two at a time) by `ThumbCache::restore`, from the opened bytes and only if they still match the hash; HEIC goes to `sips` as a private copy in the cache.
- A photo moved out of a folder library: `/full` is 404, `/thumb` is served while cached. Anything unavailable or refused is 404.
- Headers: `Cache-Control: private, no-cache` with an `ETag` (304), `nosniff`, `Cross-Origin-Resource-Policy: same-origin`. No range requests.

## Apply and undo endpoints (T4.4)
`POST /libraries/{library}/apply` and `POST /batches/{batch}/undo`; logic in `app/src/actions/batches.rs`, jobs `ApplyBatch` and `UndoBatch`.

- **Queued, always:** apply and undo read every file, and Photos can take many minutes. The request claims the library (`applying` or `undoing`, new statuses), inserts the batch and returns. One queue worker: they wait behind a running scan.
- While claimed, decisions, scans and settings are refused. A left-over scan or regroup job that finds the library claimed is dropped. Apply needs status `ready`.
- The batch row is inserted by the request; the manifest path (`apply_recorded`) and each album are saved before use. The engine's blocking thread asks the async side to save and waits.
- **Cut short:** a batch still `applying` while its lock is free is read back, never continued: new engine `apply::moved` lists what left, those rows are marked, the batch is `partial` / `interrupted`. This runs when the job is retried, and before any scan, regroup, apply or undo, so a scan cannot drop moved rows. If the library cannot be reached it stays `applying`.
- A claim older than 10 minutes with a free lock is stalled: a scan or undo may take it over, and the queued apply then cancels itself. Not so for `applying` or `undoing` while the queue holds any job (`queue::manager().sizes`): it may be waiting behind another library's scan.
- **A group is never emptied:** apply takes unmoved `reject` photos of groups with two or more unmoved photos. A group with all of them rejected is left alone (`batches.groups_skipped`, `stats.groups_all_rejected`). In folders a group is also left alone unless a photo it keeps is still on disk with the scanned size and time.
- Rows get `moved_batch_id` when moved or, in Photos, when added to the review album. Undo clears it and regroups; rows of rejects the user deleted from the review folder are removed.
- Only the newest batch with a manifest or album that is not `undone` can be undone. A batch that moved nothing and made no album does not count.
- Conflicts and failures are kept on the batch (`error_kind`, `error`, first 100 `problems`). Conflicts move nothing and leave the status as it was.
- **Photos:** if Photos knows none of the photos, the empty albums are removed at once (`remove_empty`); any that cannot be removed stay on the batch. Undo removes albums one at a time and stays `partial` while any is not found.
- **Photos keepers first:** the best album is filled before the review album, and a group's rejects are only added if Photos knows at least one photo it keeps (else counted in `groups_skipped`). If adding keepers fails, no review album is made.
- **Forget** (`DELETE /batches/{batch}`, only on the user's request; `Library.can_forget_batch` offers it): for the batch undo would take, in a library at rest. Folders: the library path still resolves to itself and holds a recorded unmoved photo (so an unplugged drive's empty mount point does not count), and `apply::manifest_gone` finds a name missing on the way to the manifest (links and permission errors count as unknown). Photos: the database can be opened and the last undo ended `albums_gone`, which another open library also causes, hence the confirm text. It deletes the batch row, which unmarks its photos, and queues a scan; no file or album is touched.
- A folder inside (or being) `_bursthunter_review` cannot be added as a library.
- `PhotosAutomation` (`app/src/services/`) holds the script runner. `BURSTHUNTER_PHOTOS_AUTOMATION=false` makes every script fail; tests set it and swap in a fake. Live checks must set it too.
- Checked live on generated fixtures with a temporary data directory and the queue worker: apply moved 15 photos, undo left the library byte-identical, requests answered in about 5 ms. The Photos flow ran only against the fake.
- The migration changes the `libraries.status` check, which rebuilds the table in SQLite; checked on a database with rows: nothing was lost.

## Apply is confirmed against what was shown (M5 QA)
- `library.stats.rejects_fingerprint` (SHA-256 over id, group and content hash of every unmoved reject, from the same read as the count and size) is posted as `rejects_fingerprint`. `start_apply` compares and claims in one write-locked transaction and refuses a mismatch. It is kept on the batch; `ApplyBatch` compares again before moving and cancels the batch otherwise.
- Review reads the summary before the groups, so a change in between can only make apply refuse.
- The confirm dialog posts the fingerprint it opened with; if the props change meanwhile, confirming waits for "Show how it is now".
- `resources/js/lib/freshness.ts` reloads the props after a history restore and on tab focus or visibility. A failed decision blocks Apply until a reload succeeds.
- Forgetting a batch sets `batches.dismissed` on the library's other batches, so their old results are not shown as news; a later undo of one clears it.
- New migration: run `laravel migrate` in `app/` for an existing debug database (release builds migrate themselves).

## Progress transport
**Polling** (T4.5, PRD S2): the pages fetch `GET /libraries/{id}/status` every second while a library is busy (`useLibraryProgress`). Broadcasting stays off (`.env.example` keeps the skeleton's `log`; tests use `discard`).

Decided from `broadcasting.md` and `websockets.md`; Reverb was not tried. It ships with the framework and needs no Redis or hosted service, but it is not trivial here:
- Reaching a browser needs a second server, `reverb:start`, on its own port (behind the `reverb` Cargo feature). `laravel dev` does not start it, and the release binary would have to run it as another child process.
- Scans run in the separate queue worker, so progress cannot be handed over in memory: it is published to Reverb (itself through the queue unless sent `immediately` / `send_now`, and the one worker is busy scanning).
- It also needs app id, key and secret (release builds read no `.env`, so they would have to be generated, and the key handed to the built frontend), Echo and `pusher-js` packages, and a loopback bind and origin list of its own: Reverb defaults to `0.0.0.0` and any origin, outside our Host check.
- Polling a loopback server costs next to nothing, and the saved row is the only state, so a reload or a restarted worker loses nothing.

`tests/scan.rs` polls the endpoint during a real scan of 100 fixture photos and sees `0 < progress_done < progress_total`.

## Other

## Thumbnails and HEIC (T1.6, S1)
- `thumbs::ThumbCache::open(dir, library)` refuses a `dir` inside that library (compared by device and inode) or inside any `*.photoslibrary`. Open one per library.
- Files: `<sha256>.jpg` (400px longest edge, no upscaling, upright, quality 82, transparency on white, no EXIF; only an RGB ICC profile is kept so Display P3 photos keep their colours). Temp file plus rename, no fsync: an entry that does not start and end like a JPEG is made again.
- `analyze::Options::thumbnails` makes them from the analysis decode. A thumbnail failure does not fail the analysis (`Progress::thumbnail_error`). `ThumbCache::thumbnail` makes missing ones, and refuses a photo whose bytes no longer match the hash.
- HEIC: `cache.with_converter(Arc::new(convert::Sips::find()?))` converts to `<sha256>.converted.jpg` (keeps EXIF; may be served as the full view). `Analysis` keeps the original's hash, stamp and capture time. Without a converter: `AnalyzeError::Unsupported`. The caller must pass `ScanReport::heic` paths to analysis as well.
- `sips` exits 0 for a missing input, so its output is always checked.

## Apply and undo (T1.7)
- `apply::apply(library, &[Reject])` takes each reject's stored `rel_path`, `stamp` and `content_hash`, so the app must persist the content hash. Files whose size, mtime or bytes differ stay put. `apply::undo(library, manifest_path)` takes the library root from the caller, never from the manifest.
- Layout: `_bursthunter_review/<YYYYMMDD-HHMMSS[-n]>/<rel path>` and `manifest.json` (version 1: from, to, size, mtime_nanos, sha256; paths relative to the library). Written and synced before the first move, never rewritten; progress is read from the file system.
- Moves use `renameat2(RENAME_NOREPLACE)` / `renameatx_np(RENAME_EXCL)` on folder handles opened without following symlinks; fallbacks are under "M1 QA fixes". New dependency: `rustix`.
- Undo moves nothing if anything is in the way. Not conflicts: the original path already holds the photo (interrupted copy; the review copy stays), or the user deleted a reject from the review folder (reported as `missing`). Undo removes no folders or manifests.
- Refused: libraries or paths inside a `*.photoslibrary` or review folder, hidden or non-photo names, a top-level `manifest.json` folder.
- Checked on real exFAT images (also mounted inside a library, to cross devices): `cargo test --test apply -- --ignored`.

## Scan benchmark (T1.8)
`cargo run --release --manifest-path engine/Cargo.toml --example bench_scan -- [N]` (default 1000; images go to `.bursthunter-data/bench/` and are removed). Apple M5, 10 cores, 32 GB; 1000 synthetic 4032x3024 JPEGs, 2.8 MB each, warm file cache, 8 workers.

| Run | Without thumbnails | With thumbnails (what the app does) |
|---|---|---|
| 1 | 109 images/s (9.2 s) | 83 images/s (12.0 s) |
| 2 | 84 images/s (11.9 s) | 47 images/s (21.5 s) |

- Scan 0.002 s and grouping under 1 ms: analysis is all the time. Peak resident memory about 560 MB (sampled with `ps`).
- Both runs were on battery at a few percent charge, and the second was clearly slower: treat them as a lower bound and re-run on mains power.
- The pictures repeat every 24 bursts, so the group count (106) says nothing about grouping.

## M1 QA fixes
- **No final name ever shows part of a photo.** Moves use, in order: a no-replace rename; a hard link then unlink; on one device with neither (exFAT), an empty file created with `O_EXCL` and the photo renamed over it; across devices, a copy to a hidden `.bursthunter-part-*` file in the destination folder, verified, published by those same means, folders synced and flushed, and only then the original unlinked.
- The exFAT step can be interrupted leaving an empty file plus a `.bursthunter-claim-*` note; `undo` removes only an empty file with that note. Without the note an empty file is a conflict. Another program writing into the empty file in the instant before the rename is not protected against (exFAT has no atomic alternative).
- Cross-device copies keep bytes, permissions, mtime and, on macOS, creation date; not xattrs (Finder tags). `undo` removes leftover partial copies only of photos it has just restored.
- `apply::apply_recorded` hands the manifest path to the caller before the first move (T4.4: insert the batch row there); an error from it aborts with nothing moved.
- A batch folder named `*.photoslibrary` is refused.
- **Duplicates need a second look:** besides hash distance, the same shape (aspect within 2%) and a matching `Analysis::signature` (32x32 gray cells: none differing by more than 12 levels, mean at most 3). Shrunk or recompressed fixture copies differ by at most 2; pictures of one backdrop with a moved subject by over 100. Edited or cropped copies are no longer duplicates. The app must store `signature` (2048 hex digits) to regroup without rehashing.
- **No far-fetched rejects:** a photo not taken in the keeper's burst (nor a copy of a shot of it) must be a near duplicate of the keeper, so bursts merge only if that holds for every shot brought in. Within a burst the F6 rule is unchanged.

## Engine notes for the backend (T3.x, T4.x)
- Store per photo: stamp (size + `mtime_nanos`), `content_hash`, `phash`, `Analysis::signature` (2048 hex), sharpness, exposure penalty, orientation-corrected width/height, captured_at_ms.
- Apply with `apply::apply_recorded`, so the batch row exists before the first move. Mark a batch undone only when `UndoReport.failed` is empty.
- Open one `ThumbCache` per library; `open` refuses a data dir inside the library or any `*.photoslibrary`. Pass `ScanReport::heic` paths to analysis too.
- On re-scan, do not prune rows under a `ScanReport::problems` path (empty path means the whole library).
- `analyze_batch` blocks: run it off the async executor. Set the engine's `opt-level` in `app/Cargo.toml` dev profile, or dev scans are slow.

## Photos schema
**Unverified: no real library has been read.** This Mac (macOS 26.6.2) has one at the default path, but on 2026-12-02 copying its database was denied by macOS (no Full Disk Access):
`cp: ~/Pictures/Photos Library.photoslibrary/database/Photos.sqlite: Operation not permitted` (same for `-wal` and `-shm`; the three files could be seen, not read). Nothing was worked around; the empty probe folder was removed. Everything below is from the public [osxphotos](https://github.com/RhetTbull/osxphotos) source (`_constants.py`, `photosdb/photosdb.py`, `photoinfo.py`, `main`), except where marked as an assumption. Check it with "Photos schema" in `docs/MANUAL_TESTS.md`.

| Photos | macOS | Asset table |
|---|---|---|
| 5 | 10.15 | `ZGENERICASSET` |
| 6 and later (osxphotos lists up to 12.3, model version 270xxxxxx) | 11 and later | `ZASSET` |
| 4 and earlier | up to 10.14 | another database layout: not supported |

Columns read from that table (all required):

| Column | Meaning |
|---|---|
| `ZUUID` | asset id, 8-4-4-4-12 hex |
| `ZDIRECTORY`, `ZFILENAME` | original at `originals/<ZDIRECTORY>/<ZFILENAME>`; a `ZDIRECTORY` starting with `/` is a referenced file outside the library |
| `ZDATECREATED`, `ZMODIFICATIONDATE` | seconds since 2001-01-01 UTC (assumption: Core Data's usual reference date) |
| `ZWIDTH`, `ZHEIGHT` | pixels |
| `ZTRASHEDSTATE` | 1 = in the trash (any non-zero value is treated so) |
| `ZHIDDEN` | non-zero = hidden |
| `ZKIND` | 0 = photo, 1 = video |

- Renditions: `resources/derivatives/<first character of UUID>/<UUID><suffix>` (for example `_1_105_c.jpeg`) and `resources/derivatives/masters/<c>/<UUID>_4_5005_c.jpeg`. `.THM` and video files sit there too.
- Assumptions: SQLite column types (the fake library's), and that Photos uses WAL mode.
- Elsewhere in the library and **not** looked at: shared albums (`resources/cloudsharing/`, `scopes/cloudsharing/`), shared moments (`scopes/momentshared/`), Shared with You (`scopes/syndication/`), edited versions (`resources/renders/`). Such assets may be listed and counted as not downloaded.
- Not filtered: burst frames that Photos itself hides in a stack (`ZVISIBILITYSTATE`).

## Photos source (T2.2)
`photos_source::read(library, cache_dir)` returns a `Listing`: assets not in the trash, each with its file or `None`, and `Counts`. Only tested against fake libraries (`fixtures::FakeLibrary`).
- SQLite: `rusqlite` 0.43 with `bundled`; its `libsqlite3-sys` 0.40.0 is the version the app's `sqlx` already locks (only one may be linked).
- The library is only read. The database, `-wal` and `-shm` are copied into a new 0700 folder under `cache_dir` (refused inside any `*.photoslibrary`), the copy is opened read-only, and the folder is removed before returning.
- A killed process leaves its `photos-db-*` folder (a copy of the database). Every `read`, and `photos_source::sweep(cache_dir)`, removes abandoned ones: each owner keeps `owner.lock` in its folder locked, and the cache folder is locked while folders are made or swept. Links are not entered, only our file names are removed, nothing recursively.
- `database/` and the three database files must resolve inside the library, else `OutsideLibrary`.
- Live WAL: no lock is taken (that would write into the library). Size and mtime of the database and `-wal` must be the same before and after copying all three, else it is retried (5 attempts, then `PhotosError::Busy`).
- Errors are typed: `PermissionDenied` (PRD P4; macOS's "Operation not permitted" maps to it), `NoAssetTable`, `MissingColumns`, `NoDatabase`, `OutsideLibrary`, `Busy` and others.
- Videos and any `ZKIND` but 0 are skipped and counted; rows without a well-formed UUID too. Hidden photos are listed and flagged: showing them is the caller's decision.
- Files: the original if it is a format the engine reads, else (missing, empty, RAW, refused) the derivative with the most bytes among jpg, png, webp and heic, else not downloaded.
- `ZDIRECTORY`/`ZFILENAME` are untrusted: no absolute paths or `..`, and the canonical file must be inside `originals/` (or `resources/derivatives/`). Referenced files are therefore not opened; they count in `refused_paths`.
- For T2.4 and the app: take capture time from the asset, not the file (renditions may carry no EXIF). Re-scan on UUID + `modified_at_ms` (PRD P7), and also on the file's path, size and mtime, since a download may not change the date.
- `FakeLibrary` creates only a new `Fake.photoslibrary`, in the temp directory or under `.bursthunter-data/fixtures/`.

## Photos albums (T2.3)
**Unverified: no script has been run against Photos.** Checked on macOS 26.6.2 only: the commands match `Photos.sdef` (Photos 11.0), the three scripts compile with `osacompile`, and app-free AppleScript showed that UTF-8 `argv`, the prefix test and the free-name loop behave.
- Constant scripts in `engine/src/photos_albums/scripts/`, run as `/usr/bin/osascript - <args>` with the script on stdin. Data is only ever `argv`; asset UUIDs and album ids are validated types.
- Removal: `photos_albums::undo` finds albums by the id returned at creation, never by name, and only while the name still starts with `BurstHunter – ` (renamed ones are left alone). `Photos.sdef` says `delete` works on albums and folders only; a unit test keeps the single `delete` to that one album.
- Names: `BurstHunter – Review YYYY-MM-DD` and `… Best …`, with ` (2)`, ` (3)` if taken. No album for an empty list.
- `apply(runner, date, picks, record)` (keepers first, see "Apply and undo endpoints"): `record` gets each album before anything is added to it; if it fails, the empty album is removed again. `ApplyError.report` lists what exists after a failure. 200 photos per script, 300 s Apple event timeout. The process is only killed after 330 s plus 10 s per argument (about 39 minutes for a full chunk).
- `ApplyReport::nothing_found()` (probably another library is open) and `remove_empty(runner, &report)`, which removes only albums for which every photo was reported unknown.
- Errors: -1743 is `NotAuthorized`; -1712, -600, -609 and the process timeout are `NotResponding`. osascript's message text is dropped, as it can quote names or ids.
- A timeout or crash while creating can leave an empty album whose id we never got.
- Assumptions: media item id is `<UUID>/L0/001` (the bare UUID is tried next); an unknown item or album gives error -1728; `album id` also finds an album the user moved into a folder.
- Scripts act on the library Photos has open. With another one open, photos come back as `not_found` and undo says `gone`: the UI should say so and keep the batch undoable.

## Sources (T2.4)
- `source::analyze_source(&Source, previous stamps, &analyze::Options, progress)` lists a folder or a Photos library, analyses what changed and returns items, outcomes, `gone` keys and counts. Group with `Candidate::new(&item.rel_path, &analysis)`.
- Key: relative path (folder) or asset UUID (Photos). `ChangeStamp` (serde: store it as one value) holds file path, size, mtime, and for Photos UUID, modification date and capture date. Store it only for analysed photos.
- Photos capture time is the asset's (`TimeSource::Asset`); only an asset without a date uses EXIF or mtime. Width and height are those of the file analysed, also for a rendition.
- **Hidden Photos assets are left alone:** not analysed, thumbnailed, grouped or put in albums; only counted. The user hid them, and an album would show them again. A photo hidden later appears in `gone`.
- `gone` also lists photos that are no longer downloaded. `FakeLibrary::from_fixtures` copies a fixture folder into a fake library.
- Thumbnails inside the scanned library are refused, even from a cache opened for another one.

## Deferred from M2 QA
- Done in T3.2: `photos_source::sweep` runs when the app starts (M2 QA 1).
- T4.4/T5: when `ApplyReport::nothing_found()`, warn that Photos probably has another library open, offer `remove_empty`, and keep the batch undoable (M2 QA 2). A partly unfound apply needs the warning too.
- Done in T4.1: `Sips` is attached to the thumbnail cache (M2 QA 5).
- Fixed in the engine after the review: 1, 3, 4, 6, 7 and the engine side of 2.

## Known issue (after T6.4)
- Fixed (2026-12-03): on drives without safe renames (exFAT), a kill after a move but before its claim note was removed left an empty note that a retried undo did not delete. `undo` now removes the notes of the batch's photos, but only an empty regular file with the note's exact name, and only after reading the photo whole at its original path; the note in the batch folder only if its name is free or holds the photo too.
- Left on purpose: a note beside an empty reservation in the batch folder (apply killed before the rename; both stay, the original is intact); notes where the photo is not whole at its original path (edited, moved or removed since). Notes are only cleared by an `undo` of their batch that is not refused.
