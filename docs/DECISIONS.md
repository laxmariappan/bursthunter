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
(filled by T0.3: path to the framework's bundled Markdown docs for the installed version)

## Database
SQLite, file at `.bursthunter-data/bursthunter.sqlite`.

## Progress transport
(filled by T4.5: broadcasting or polling, and why)

## Photos schema
(filled by T2.1: tables/columns used, macOS version, verified or unverified)

## Other
