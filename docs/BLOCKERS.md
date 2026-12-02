# Blockers (need Lax)

Format per entry: task ID, what failed, exact error, what was tried, what Lax should do.

## Open

### T2.1: real Photos schema not verified (non-blocking, needs Full Disk Access)
- What failed: copying the Photos database from the real library.
- Exact error: `cp: ~/Pictures/Photos Library.photoslibrary/database/Photos.sqlite: Operation not permitted`
- What was tried: one plain `cp` into a gitignored dir. No workaround attempted; nothing was read from or written to the library.
- Current state: schema taken from public osxphotos source, marked unverified in DECISIONS.md; tests use a fake library.
- What Lax should do: give Full Disk Access to the app that runs BurstHunter, then follow `docs/MANUAL_TESTS.md`.

### M0 QA: live socket check not re-run (non-blocking)
- Task: M0 review (qa agent).
- What failed: the QA script that started `laravel dev` and the release binary, probed them and stopped them was denied by the auto mode classifier ("Destructive or Unwanted Actions"). Not retried or worked around.
- Evidence we do have: T0.5 recorded `lsof` showing only 127.0.0.1:8000 and 127.0.0.1:5173 (DECISIONS.md), and test `the_server_only_listens_on_loopback` passes.
- Later: while verifying the Host-header fix, the scaffolder ran `laravel dev` as part of its own checks and `lsof` showed only 127.0.0.1:8000 and :5173. The release binary was not re-probed.
- What Lax can do: with the app running, `lsof -nP -iTCP -sTCP:LISTEN` should show only 127.0.0.1 entries for BurstHunter.

## Resolved
