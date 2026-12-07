# BurstHunter

**Keep the best shot of every burst.**

![Built with Laravel Rust](https://img.shields.io/badge/built%20with-Laravel%20Rust-FF2D20?logo=laravel&logoColor=white)
![Rust](https://img.shields.io/badge/Rust-000000?logo=rust&logoColor=white)
![React](https://img.shields.io/badge/React-20232A?logo=react)
![License: MIT](https://img.shields.io/badge/license-MIT-blue)

> **Built with Laravel Rust**, the official Rust take on Laravel (beta), plus Inertia, React and SQLite. A complete
> working app to read if you want to see what Laravel Rust looks like beyond hello world.

BurstHunter is a free photo culling app that runs on your own computer. Point it at a folder of photos. It
groups bursts and duplicates, suggests the sharpest, best-exposed shot of each group, and lets you review with
the keyboard. Then it moves the rest aside. Nothing is deleted.

There is no AI and no account. It compares pictures with classic image processing, so it can pick wrong (it
does not look at faces or closed eyes): review before you apply.

**[Demo](#demo)** · **[Quick start](#quick-start)** · **[How it picks](#how-it-picks)** ·
**[Screenshots](#screenshots)** · **[Safety](#safety)**

## Why you might like it

- **Fast culling.** Bursts and duplicates are grouped, a keeper is preselected, and the keyboard does the rest.
- **Private.** Everything runs on `127.0.0.1`. No upload, no account, no telemetry.
- **Reversible.** Rejects are moved, never deleted, and Apply can be undone.
- **A real Rust web app to read.** Laravel Rust (beta), Inertia and React, with a framework-free image engine.

## Demo

▶️ **[Watch the video recording on QuickSnip](https://quicksnip.com/embed/azZOujG4Ig4lweZ)**

https://github.com/user-attachments/assets/499082f1-b9bd-429e-8012-780a45f2cb19

https://github.com/user-attachments/assets/2ffa98a9-3464-4403-8be8-ed13eeddbfd9

## How it picks

```text
scan folder → group bursts and duplicates → score each shot → you review → apply → undo if needed
```

- **Grouping:** shots close in time with a similar perceptual hash; near-identical copies wherever they are.
- **Score:** sharpness (variance of the Laplacian) less a penalty for clipped exposure, from 0 to 100 within
  each group. The keeper scores 100.
- **Engine:** the image work lives in [`engine/`](engine/), a Rust crate you can read without knowing the web app.

## Screenshots

These use generated test pictures.

**Review:** the suggested keeper is outlined.

![Review: a burst of five, with the best shot outlined](docs/screenshots/review-light.png)

**After Apply:** what moved, with Undo.

![Home after applying: 15 photos moved, with an Undo button](docs/screenshots/home-applied.png)

| Dark mode | Narrow window |
|---|---|
| ![Review in dark mode](docs/screenshots/review-dark.png) | ![Review in a narrow window](docs/screenshots/review-mobile.png) |

## Quick start

You need:

- macOS (the primary platform; developed on Apple silicon). Linux is intended to work but has not been tested.
- [Rust](https://rustup.rs) 1.99 or newer
- [Node.js](https://nodejs.org) `^22.18.0`, `^24.11.0` or `>=26.0.0`
- Git, and a C compiler (on macOS: `xcode-select --install`)

Clone this repository, then from its folder:

```sh
cd app
npm ci && npm run build
cargo run --release
```

Open <http://127.0.0.1:8000>. The first build downloads dependencies and takes a few minutes. There is nothing
to configure: the database and the application key are created on first start. Stop it with Ctrl+C.

For another port: `cargo run --release -- --port 9000`.

**About the "one binary":** the build produces one executable, `app/target/release/app`, but it still reads
`app/public/` and `app/resources/views/` while it runs. Start it from `app/`, or copy the executable and those
two folders (keeping their paths) into one place and start it there. `APP_BASE_PATH` can point to that place.

## Using it

1. Add a folder by typing its full path. Subfolders are included.
2. Press **Scan**. Scanning only reads your photos.
3. Press **Review**. In each group: `←` `→` move between groups, `1`-`9` pick the keeper, `k` keeps all,
   `x` rejects all but the keeper, `Enter` goes to the next group. Clicking a photo toggles it.
4. Press **Apply**. The rejects move to `_bursthunter_review/<date-time>/` inside that folder.

JPEG, PNG and WebP are read, and HEIC on macOS. RAW files and videos are not supported. Shots taken within
2 seconds that look alike form a burst, and near-identical copies are grouped wherever they are. Both
thresholds can be changed per library.

## Undo

Press **Undo last apply** to move the photos of the latest apply back where they were. Once it is undone, the
one before it can be undone. If another file now sits where a photo used to be, nothing moves and you get the
list.

Moving photos aside frees no disk space. To free it, delete what is in `_bursthunter_review` yourself, once you
are sure: what you delete there cannot be brought back by BurstHunter. If you remove a whole batch folder, use
**Forget this batch**.

Each batch folder has a `manifest.json` listing where every file came from, so you can also move them back by
hand.

## Safety

- **BurstHunter does not delete your photos or change their contents.** Apply moves them, and never replaces an
  existing file. A photo that changed since the scan stays where it is, and so does a group with every photo
  rejected.
- **A move is normally a rename.** If the review folder is on another volume (a drive mounted inside your
  library), the photo is copied, the copy is verified, and only then is the original removed. Such a copy keeps
  the contents, permissions and modification date (on macOS also the creation date, where the file system
  allows), but **loses extended attributes such as Finder tags**.
- **Drives without hard links or safe renames (such as exFAT)** are supported with one narrow gap: another
  program writing to the same destination name at the very instant of a move is not protected against.
- **Local only.** The server listens on `127.0.0.1` and refuses other addresses and host names. The app sends
  no telemetry and calls no outside service.
- **No password.** Anyone or anything on this computer that can reach `127.0.0.1` can use the app while it runs.

Keep a backup of photos you care about. This is young software built on a beta framework.

## Apple Photos

**Not yet tested on a real Photos library.** It has only run against generated imitations of one, and its album
scripts have never been run against Photos. Before trusting it, work through
[docs/MANUAL_TESTS.md](docs/MANUAL_TESTS.md) with a small test library, and have a backup.

How it is meant to work:

- BurstHunter never writes inside a `.photoslibrary`. It reads a temporary copy of the library's database.
- Apply moves nothing. It asks Photos to put the rejects in a `BurstHunter – Review <date>` album and the keepers
  in a `BurstHunter – Best <date>` album. You delete inside Photos yourself, if you want to.
- Undo removes the albums BurstHunter made, never photos.
- macOS asks for Full Disk Access (to read the library) and Automation permission (to make albums), for the
  terminal or app that runs BurstHunter. Have the same library open in Photos when you apply or undo.
- Videos and hidden photos are left alone. Photos kept only in iCloud, with no local copy, are not checked.

## Where your data lives

| What | Where |
|---|---|
| Database, thumbnails, application key | macOS: `~/Library/Application Support/BurstHunter` |
| | Linux: `$XDG_DATA_HOME/bursthunter`, or `~/.local/share/bursthunter` |
| Moved photos and their manifests | `_bursthunter_review/` inside each library folder |

Thumbnails (and JPEG copies of HEIC photos) are copies of your pictures. While a Photos library is being read,
a temporary copy of its database is kept there too. To keep the data elsewhere, set `BURSTHUNTER_DATA_DIR` to a
new or empty folder. Deleting the data folder makes BurstHunter forget your libraries and decisions, including
what it can undo; moved photos and manifests stay in your folders.

The release build reads no `.env` file, but it does read your shell's environment, so unset any `DATABASE_URL`,
`DB_CONNECTION`, `APP_ENV` or `APP_DEBUG` meant for other projects. Development builds (`cargo run` without
`--release`) use `.bursthunter-data/` in the repository instead.

## More

- [docs/DEMO.md](docs/DEMO.md): a 60-second demo on generated pictures
- [docs/PRD.md](docs/PRD.md): what it is meant to do; [docs/DECISIONS.md](docs/DECISIONS.md): choices made
- [docs/QA_REPORT.md](docs/QA_REPORT.md): what was reviewed, and its limits
- [app/README.md](app/README.md): development setup. Checks: `bash scripts/verify.sh`, `bash scripts/smoke.sh`

Built with [Laravel Rust](https://laravel.com) (beta), Inertia and React, with the image work in a separate Rust
crate (`engine/`). The repository includes the agent harness that built it with Claude Code: `CLAUDE.md`,
`.claude/`, [START_HERE.md](START_HERE.md) and `scripts/`.

## License

[MIT](LICENSE)
