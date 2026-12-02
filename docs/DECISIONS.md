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
| Cargo features | `database-postgres`, `redis`, `sqs` (SQLite switch is T0.4; see `database.md`) |
| Frontend | Inertia 3.8.0, React 19.3.0, TypeScript 5.9.3, Tailwind 4.3.3, Vite Plus 1.8.0 |
| Shipped extras | session auth guard, `User` model, users/sessions, cache and jobs migrations. PRD has no login: add no auth routes |

- `package.json` asks for Node `^22.18.0 || ^24.11.0 || >=26.0.0`; this machine's default is v20.20.0. `npm run types:check` and `npm run build` pass on it anyway. `vp dev` and `vp check` are untested on 20.
- `app/.cargo/config.toml` moves Cargo's build dir to `{cargo-cache-home}/build/laravel-rust`; final binaries still land in `app/target/`.
- SQLite files are ignored by the root `.gitignore`, not `app/.gitignore`.
- `app/.github/workflows/ci.yml` is inert: GitHub only runs workflows from the repo-root `.github/`.

## Database
SQLite, file at `.bursthunter-data/bursthunter.sqlite`.

## Progress transport
(filled by T4.5: broadcasting or polling, and why)

## Photos schema
(filled by T2.1: tables/columns used, macOS version, verified or unverified)

## Other
