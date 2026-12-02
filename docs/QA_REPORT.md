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
