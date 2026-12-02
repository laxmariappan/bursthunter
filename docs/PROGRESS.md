# Progress log

## Final summary (2026-12-02)
- Board finished: 34 of 34 tasks done, 0 blocked.
- `scripts/verify.sh` OK (310 tests passed, 0 failed, 3 ignored); `scripts/smoke.sh` OK.
- Folder libraries work end to end: scan, review, apply, undo (byte-identical on generated fixtures).
- Apple Photos is built but UNVERIFIED on a real library (P2-P7): see `docs/BLOCKERS.md`.
- Run, from `app/`: `npm ci && npm run build`, then `cargo run --release`; open http://127.0.0.1:8000.
- Release binary is about 45 MB and needs `app/public/` and `app/resources/views/` beside it.
- By hand: `docs/MANUAL_TESTS.md` (Full Disk Access, Automation) on a small test library.
- Before pushing: review personal and machine details in `docs/`, and `.claude/settings.json` allow rules.
- exFAT stray claim note after a kill: fixed 2026-12-03; remaining deliberate cases in DECISIONS. QA: `docs/QA_REPORT.md`.

Append-only. Format: `YYYY-MM-DD HH:MM T#.# done|failed|blocked: one line`

2026-12-02 14:59 T0.1 done: preflight exits 0; rustc 1.100.1, Laravel CLI 0.3.0 at ~/.laravel/bin (shell profiles untouched)
2026-12-02 14:59 T0.2 done: repo and .gitignore already present from kit clone; git log verified
2026-12-02 15:04 T0.3 done: Laravel Rust 0.1.4 app created in app/; docs path recorded
2026-12-02 15:11 T0.4 done: app on SQLite (.bursthunter-data/bursthunter.sqlite); redis/sqs/postgres dropped; verify OK
2026-12-02 15:15 T0.5 done: GET http://127.0.0.1:8000 -> 200; app + Vite listen on 127.0.0.1 only; verify now runs types:check
2026-12-02 15:18 T0.6 done: engine crate bursthunter-engine added as path dependency; cargo build OK
2026-12-02 15:26 M0 done: QA PASS; applied QA fixes (loopback Host allowlist, demo/auth routes removed, clippy no-unwrap in app)
2026-12-02 15:33 T1.1 done: fixture generator: 25 images, 5 groups, 5 singles, expected.json; deterministic
2026-12-02 15:35 T1.2 done: scan module: sorted FileEntry, skips hidden/review/photoslibrary, no symlink following, HEIC counted
2026-12-02 15:38 T1.3 done: meta module: EXIF DateTimeOriginal (UTC ms) with mtime fallback, oriented width/height
2026-12-02 15:44 T1.4 done: analyze module: dHash, Laplacian sharpness, exposure penalty, SHA-256; blurred<sharp for all sigma
2026-12-02 15:48 T1.5 done: group module: bursts + duplicates + keeper; fixtures match expected.json exactly
2026-12-02 15:53 T1.6 done: thumbs module: 400px EXIF-stripped JPEG cache by content hash; HEIC via sips (S1)
2026-12-02 16:01 T1.7 done: apply/undo: journaled manifest, no-clobber moves, SHA-256 round trip identical
2026-12-02 16:03 T1.8 done: bench: 1000x12MP, 47-83 img/s with thumbnails, 84-109 without, ~560MB peak (M5, low battery, lower bound)
2026-12-02 16:17 M1 done: QA must-fix (interrupted undo) and 4 findings fixed; engine 142 tests pass
2026-12-02 16:25 T2.1 done: Photos schema section in DECISIONS (unverified: no Full Disk Access)
2026-12-02 16:25 T2.2 done: photos_source: read-only DB copy, both schemas, original/derivative resolution; fake-library tests
2026-12-02 16:30 T2.3 done: photos_albums: argv-only AppleScript, 200-item chunks, undo deletes only BurstHunter albums by id; fake runner tests
2026-12-02 16:30 checkpoint: Mac battery 1%. Committed through T2.3. Next T2.4. Any uncommitted changes after a shutdown are a partial T2.4: review before committing.
2026-12-02 16:33 T2.4 done: Source abstraction: folder and fake-Photos fixtures give the expected grouping
2026-12-02 16:34 T2.5 done: MANUAL_TESTS.md: 25-step checklist for the real Mac
2026-12-02 16:37 M2 done: QA PASS, no must-fix; follow-ups recorded in DECISIONS "Deferred from M2 QA"
2026-12-02 17:45 checkpoint: battery about empty. Tree clean through M2 QA. Next T3.1. Uncommitted changes after a shutdown are a partial T3.1: review before committing.
2026-12-02 17:52 T3.1 done: migrations + models for libraries/photos/groups/batches; SQLite WAL + busy timeout; 9 model tests
2026-12-02 17:55 M2 QA findings applied (stale DB copy sweep, symlinked database refused, timeouts, docs)
2026-12-02 18:02 T3.2 done: app data dir: .bursthunter-data in dev, OS app-data in release, 0700; release self-migrates, generates APP_KEY
2026-12-02 18:10 T4.1 done: ScanLibrary + RegroupLibrary jobs, worker spawned by serve; 13 scan tests
2026-12-02 18:18 T4.2 done: routes + controllers for home, add, scan, status, review, decisions, settings; 16 route tests
2026-12-02 18:23 T4.3 done: safe image serving: O_NOFOLLOW open, traversal and symlink escapes 404
2026-12-02 18:32 T5.1 done: Home page: add forms, library cards with stats, 1s polling progress; checked in headless Chrome
2026-12-02 18:39 T5.2 done: Review page: F8 keyboard UX, lightbox, pagination, S3 settings; checked in headless Chrome
2026-12-02 18:54 T4.4 done: apply/undo endpoints: queued jobs, manifest-first, byte round trip; Photos albums via fake runner
2026-12-02 18:56 T4.5 done: progress by 1s polling (broadcasting needs a second server); mid-scan progress test
2026-12-02 21:02 M3-M4 QA review: FAIL, 1 must-fix (undo stuck when batch folder is gone); fixing
2026-12-02 21:13 M3-M4 done: QA findings fixed (forget-batch for removed batch folder, review-folder refusal, keeper check); 302 tests pass
2026-12-02 21:25 T5.3 done: apply/undo UI with confirm and summaries, Photos copy, P4/P5 help screens; folder round trip checked in headless Chrome
2026-12-02 21:48 T5.4 done: polish: logo, skeletons, empty states, dark mode, mobile, screenshots; fixed SQLite lock (flaky tests, 500 on contended decision)
2026-12-02 22:10 M5 done: QA must-fix (stale page could drive Apply) and 4 UI findings fixed; 307 tests pass
2026-12-02 22:16 T6.1 done: smoke.sh end to end exits 0: add, scan, review matches expected.json, apply, undo byte-identical
2026-12-02 22:25 T6.2 done: release: 44.8 MiB binary, first 200 in ~31 ms; needs public/ and resources/views/ beside it; non-loopback --host refused
2026-12-02 22:31 T6.3 done: README quick start tested on a fresh clone; docs/DEMO.md 60-second script
2026-12-02 22:57 T6.4 done: final QA: all PRD items pass except real Apple Photos (P2-P7, in BLOCKERS); verify and smoke OK
2026-12-03 00:36 T6.4 done: follow-up: undo removes stale exFAT claim notes once the photo is verified whole; 315 tests pass, ignored exFAT tests pass
