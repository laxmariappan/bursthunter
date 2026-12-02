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
| Shipped extras | session auth guard, `User` model, users/sessions, cache and jobs migrations. PRD has no login: add no auth routes |

- `package.json` asks for Node `^22.18.0 || ^24.11.0 || >=26.0.0`; this machine's default is v20.20.0. `npm run types:check` and `npm run build` pass on it anyway. `vp dev` and `vp check` are untested on 20.
- The skeleton's shared Cargo `build-dir` (`~/.cargo/build/laravel-rust`) is removed from `app/.cargo/config.toml`, as `development.md` allows. With it, two checkouts of this app shared artifacts: after a temporary copy was deleted, this repo reused its test binary, which still pointed at the copy (`unable to open database file`). Builds now stay in `app/target/`.
- SQLite files are ignored by the root `.gitignore`, not `app/.gitignore`.

## Database
SQLite, file at `.bursthunter-data/bursthunter.sqlite`.

Set up in T0.4, following the bundled `database.md`:
- `app/Cargo.toml` features: `database-sqlite` only. `database-postgres`, `redis` and `sqs` are gone (each is only needed for its own driver). `opentelemetry` is not enabled.
- `app/src/config/database.rs` defaults to the `sqlite` connection at `sqlite://../.bursthunter-data/bursthunter.sqlite?mode=rwc`, relative to `app/`. `DB_CONNECTION` and `DATABASE_URL` still override it.
- A `booted` hook in `app/src/app.rs` creates `.bursthunter-data/`.
- Session, cache and queue use the `database` drivers, set in `.env` / `.env.example`.
- Tests use their own database copies under `app/storage/app/` (override in `src/testing.rs`), never the real data directory.
- Fresh clone, no hand editing: in `app/`, run `npm ci && npm run build`, `laravel key:generate` (creates `.env` from `.env.example`), then `laravel migrate`.
- Run the app and its commands from `app/`: `.env` and the relative paths depend on it.

## Loopback binding (T0.5)
- App server (dev and release): `app/src/config/server.rs` sets the host to `127.0.0.1` in code, so `SERVER_HOST` and Laravel Cloud's `::` default are ignored (`tests/server.rs`). The framework already defaults to `127.0.0.1:8000`; `SERVER_PORT` still changes the port. Only an explicit `serve --host=...` flag can override the address: never pass it.
- Vite dev server: `server.host` in `app/vite.config.ts` is `127.0.0.1` (was `localhost`).
- Reverb is not enabled. If it ever is, it defaults to `0.0.0.0`: bind it to `127.0.0.1` the same way.
- Node: `scripts/node-env.sh` prepends an already-installed Node that satisfies `package.json` engines (here v24.22.2 from Herd's nvm) to PATH for that process only. `verify.sh` and `smoke.sh` source it. Dev server, from `app/`: `../scripts/node-env.sh ~/.laravel/bin/laravel dev`.
- Result (2026-12-02): `laravel dev` gave `GET http://127.0.0.1:8000` status 200. Its only listeners were `127.0.0.1:8000` (app) and `127.0.0.1:5173` (Vite). The `cargo build --release` binary also gave 200, listening only on `127.0.0.1:8000`. All processes were stopped.

## Engine crate (T0.6)
`engine/` (`bursthunter-engine`) is a standalone, framework-free library; the app is not a workspace, so it is a path dependency (`../engine`) with its own `Cargo.lock` and `target/`. Non-test builds deny `clippy::unwrap_used` and `clippy::expect_used` (attribute in `lib.rs`).

## Local only (PRD principle 2)
- Removed the fonts.bunny.net stylesheet from `resources/views/app.html`; the CSS falls back to system fonts.
- Removed the OTLP/Sentry examples and cloud service keys from `.env.example`; mail and SMS use `log`.
- Deleted the skeleton's `app/.github/workflows/ci.yml` (inert in a subfolder, and assumed PostgreSQL).

## Progress transport
(filled by T4.5: broadcasting or polling, and why)

## Photos schema
(filled by T2.1: tables/columns used, macOS version, verified or unverified)

## Other
