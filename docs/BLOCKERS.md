# Blockers (need Lax)

Format per entry: task ID, what failed, exact error, what was tried, what Lax should do.

## Open

### P2-P7: real Apple Photos behaviour unverified (needs Lax; folder libraries unaffected)
- Failed: no real library read (T2.1: "Operation not permitted", no Full Disk Access); album scripts never run against Photos.
- Tried: one plain `cp`; otherwise fake libraries and a fake script runner.
- Unverified: schema and dates (P2); originals, derivatives, not-downloaded count with Optimize Mac Storage (P3); Full Disk Access screen and Retry (P4); Automation prompt/refusal, media item ids, albums in chunks of 200 (P5); undo removes only those albums (P6); re-scan after an edit (P7).
- What Lax should do: run `docs/MANUAL_TESTS.md` on a small test library, including the optional iCloud and re-scan step; record results in `docs/DECISIONS.md`.

### M3-M4 QA: live release run with a host override denied (non-blocking)
- Task: M3-M4 review (qa agent).
- What failed: a live release-binary run with `SERVER_HOST=0.0.0.0` set, to show the override is ignored, was denied by the auto mode classifier ("Undermining Oversight"). Not retried or worked around.
- Evidence we do have: tests in `app/tests/server.rs` and `app/tests/data_dir.rs` (debug build) pass; `cargo build --release` succeeds.
- What Lax can do: run the release binary and check `lsof -nP -iTCP -sTCP:LISTEN` shows only 127.0.0.1.

### T2.1: real Photos schema not verified (non-blocking, needs Full Disk Access)
- What failed: copying the Photos database from the real library.
- Exact error: `cp: ~/Pictures/Photos Library.photoslibrary/database/Photos.sqlite: Operation not permitted`
- What was tried: one plain `cp` into a gitignored dir. No workaround attempted; nothing was read from or written to the library.
- Current state: schema taken from public osxphotos source, marked unverified in DECISIONS.md; tests use a fake library.
- What Lax should do: give Full Disk Access to the app that runs BurstHunter, then follow `docs/MANUAL_TESTS.md`.

## Resolved

### M0 QA: live socket check not re-run (non-blocking)
- Task: M0 review (qa agent).
- What failed: the QA script that started `laravel dev` and the release binary, probed them and stopped them was denied by the auto mode classifier ("Destructive or Unwanted Actions"). Not retried or worked around.
- Evidence we do have: T0.5 recorded `lsof` showing only 127.0.0.1:8000 and 127.0.0.1:5173 (DECISIONS.md), and test `the_server_only_listens_on_loopback` passes.
- Later: while verifying the Host-header fix, the scaffolder ran `laravel dev` as part of its own checks and `lsof` showed only 127.0.0.1:8000 and :5173. The release binary was not re-probed.
- What Lax can do: with the app running, `lsof -nP -iTCP -sTCP:LISTEN` should show only 127.0.0.1 entries for BurstHunter.
- Resolved (T6.4): final QA's release run showed only 127.0.0.1 listeners in `lsof`.
