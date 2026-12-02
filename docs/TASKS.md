# BurstHunter: Task Board

The orchestrator works top to bottom. A task is done only when its **Verify** line passes.
Mark `[x]` when done, `[!]` when blocked (see `BLOCKERS.md`). Owner = subagent to delegate to.

Repo layout target:
```
./CLAUDE.md          harness rules (this kit)
./docs/              PRD, tasks, progress, decisions
./scripts/           preflight, verify, smoke
./engine/            bursthunter-engine: pure Rust library, no framework
./app/               Laravel Rust application (created by `laravel new app --rust`)
```

---

## M0: Preflight and scaffold
- [x] **T0.1** Run `scripts/preflight.sh`. Install anything missing that the script says can be auto-installed. Record tool versions in `DECISIONS.md`. Owner: `scaffolder`. Verify: preflight exits 0.
- [x] **T0.2** `git init` at repo root (if not a repo), add `.gitignore` (target/, node_modules/, .bursthunter-data/, *.sqlite, fixtures output). First commit. Owner: `scaffolder`. Verify: `git log` shows commit.
- [x] **T0.3** Create the app: `laravel new app --rust` (non-interactive flags if the CLI offers them). Read `app/CLAUDE.md`, `app/AGENTS.md`, and the skills it ships. Locate the framework's bundled Markdown docs for the installed version and write their path into `DECISIONS.md` under "Docs location". Owner: `scaffolder`. Verify: `app/Cargo.toml` exists; docs path recorded.
- [x] **T0.4** Switch the app to SQLite using the documented Cargo feature. DB file lives in `.bursthunter-data/bursthunter.sqlite` (gitignored). Owner: `scaffolder`. Verify: `laravel migrate` succeeds.
- [x] **T0.5** Bind dev server to `127.0.0.1` only. Start `laravel dev` in background, curl `http://127.0.0.1:8000` returns 200, then stop it. Owner: `scaffolder`. Verify: status 200 logged in PROGRESS.
- [x] **T0.6** Create `engine/` as a library crate `bursthunter-engine` and add it to the app as a path dependency (or workspace member if the app is a workspace). Owner: `scaffolder`. Verify: `cargo build` in `app/` succeeds.

## M1: Engine (pure Rust, heavily tested)
- [x] **T1.1** Fixture generator: `cargo run -p bursthunter-engine --example make_fixtures -- <out>` (or `--manifest-path engine/Cargo.toml`). Generates deterministic images: 3 bursts of 5 (timestamps 0.5s apart via EXIF, or a sidecar mtime set with `filetime`), each burst has 1 sharp + blurred variants (Gaussian blur σ 1,2,3,4); 2 exact duplicates; 1 near duplicate (resized + recompressed); 5 unrelated singles; 1 over-exposed variant. Writes `expected.json` describing correct groups and best picks. Owner: `engine`. Verify: example runs, files + expected.json exist.
- [x] **T1.2** `scan` module: walk folder, filter extensions, skip hidden + `_bursthunter_review`, return `FileEntry { rel_path, size, mtime }`. Owner: `engine`. Verify: unit tests.
- [x] **T1.3** `meta` module: EXIF `DateTimeOriginal` → fallback mtime; width/height. Owner: `engine`. Verify: unit tests.
- [x] **T1.4** `analyze` module: decode, downscale to 512px longest edge, phash, Laplacian variance, exposure penalty. Parallel with `rayon`. Owner: `engine`. Verify: test "blurred scores lower than sharp" for every σ.
- [ ] **T1.5** `group` module: burst grouping + duplicate grouping + best pick, configurable thresholds. Owner: `engine`. Verify: integration test on fixtures matches `expected.json` exactly.
- [ ] **T1.6** `thumbs` module: 400px JPEG thumbnails in a cache dir keyed by content hash. Owner: `engine`. Verify: unit test.
- [ ] **T1.7** `apply` module (folder sources): move rejects to `_bursthunter_review/<batch>/`, preserve rel paths, write manifest; `undo(manifest)` restores; refuses on conflicts. Owner: `engine`. Verify: test round-trip with SHA-256 checksums identical.
- [ ] **T1.8** Benchmark example: time a scan of N generated images; log images/sec in PROGRESS. Owner: `engine`. Verify: number recorded.

## M2: Apple Photos source (engine side)
- [ ] **T2.1** Research step: read-only inspect the real schema ONLY if running on macOS and a library exists (copy the DB first, never open the original). Document tables/columns used in `DECISIONS.md`. If not on macOS, document the schema assumptions from public sources and mark "unverified". Owner: `photos`. Verify: DECISIONS has a "Photos schema" section.
- [ ] **T2.2** `photos_source` module: copy DB (+wal/shm) to cache, detect `ZASSET` vs `ZGENERICASSET`, list non-trashed assets with UUID, filename, directory, date, dims; resolve original or derivative path; report counts: total, local, not downloaded. Owner: `photos`. Verify: tests against a generated fake `.photoslibrary` fixture.
- [ ] **T2.3** `photos_albums` module: generate and run `osascript` to create `BurstHunter – Review <date>` / `BurstHunter – Best <date>` and add items in chunks of 200; delete those albums for undo. Pure function that builds the script is unit-tested; execution is behind a trait so tests use a fake runner. Owner: `photos`. Verify: unit tests on generated AppleScript.
- [ ] **T2.4** `Source` abstraction so `analyze`/`group` don't care where files come from. Owner: `engine`. Verify: folder + fake-photos fixtures both pass grouping tests.
- [ ] **T2.5** Write `docs/MANUAL_TESTS.md`: step-by-step checks Lax runs on his real Mac (Full Disk Access, Automation prompt, album appears, undo removes album). Owner: `photos`. Verify: file exists.

## M3: App data layer
- [ ] **T3.1** Migrations + models for libraries, photos, groups, batches (PRD §6). Follow Laravel Rust conventions from the bundled docs. Owner: `backend`. Verify: `laravel migrate` fresh succeeds; model tests pass.
- [ ] **T3.2** App data dir: `.bursthunter-data/` in dev; OS app-data dir in release. Thumbnail cache + Photos DB copies live here. Owner: `backend`. Verify: test.

## M4: Jobs and HTTP
- [ ] **T4.1** `ScanLibrary` queue job: calls engine, upserts photos, updates progress every N files, then groups, sets status `ready`. Idempotent re-scan. Owner: `backend`. Verify: feature test on fixtures.
- [ ] **T4.2** Routes + controllers from PRD §6 with validation. Owner: `backend`. Verify: feature tests per route.
- [ ] **T4.3** Safe image serving: canonicalize, ensure inside registered library (or Photos originals/derivatives dir, or thumb cache), stream with correct content-type. Owner: `backend`. Verify: tests incl. `../` traversal and symlink escape return 404.
- [ ] **T4.4** Apply + undo endpoints using engine `apply` (folder) or `photos_albums` (Photos). Owner: `backend`. Verify: feature tests.
- [ ] **T4.5** Live progress: try broadcasting; else polling endpoint. Record decision. Owner: `backend`. Verify: progress visible in test.

## M5: UI (Inertia + React + Tailwind)
- [ ] **T5.1** Home: libraries list with stats, "Add Folder" + "Add Apple Photos" forms, scan buttons, progress bars. Owner: `frontend`. Verify: build passes; page renders in smoke test.
- [ ] **T5.2** Review: group cards, best highlighted, keep/reject toggles, scores, keyboard shortcuts (PRD F8), pagination. Owner: `frontend`. Verify: build passes; component tests if the stack has them.
- [ ] **T5.3** Apply/summary + Undo UI; Photos-specific copy ("Added to album, delete them in Photos"). Permission help screens (P4, P5). Owner: `frontend`. Verify: build passes.
- [ ] **T5.4** Polish: empty states, loading skeletons, dark mode, a tiny logo. Calm, photo-first design. Owner: `frontend`. Verify: build passes.

## M6: Ship
- [ ] **T6.1** `scripts/smoke.sh`: start app on fixtures, run full flow via HTTP (add → scan → poll → review JSON → apply → check files → undo → checksums). Owner: `qa`. Verify: smoke exits 0.
- [ ] **T6.2** Release build: frontend build + `cargo run --release` produces one binary; document size and startup time. Owner: `scaffolder`. Verify: binary runs, `/` returns 200.
- [ ] **T6.3** `README.md` (3-command quick start, screenshots placeholder, safety promises) and `docs/DEMO.md` (60-second showcase script). Owner: `scaffolder`. Verify: files exist.
- [ ] **T6.4** Final QA review against every PRD acceptance criterion; write `docs/QA_REPORT.md` with pass/fail per ID. Owner: `qa`. Verify: report exists, all MUSTs pass or are in BLOCKERS.
