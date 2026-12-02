# BurstHunter

**Hunts down your bursts. Keeps the best shot.**

BurstHunter is a local, private photo culling app. Point it at a folder or your Apple Photos
library. It finds bursts and duplicates, scores every shot for sharpness and exposure,
and picks the best one in each group. You review with the keyboard, press Apply, and
reclaim gigabytes.

- 🔒 **100% local.** Runs on `127.0.0.1`. Your photos never leave your machine.
- 🗑️ **Never deletes.** Folder mode moves rejects to `_bursthunter_review/`. Apple Photos mode
  only creates albums; you delete inside Photos yourself. Every batch is undoable.
- ⚡ **Fast.** Built in Rust with [Laravel Rust](https://laravel.com) (beta).
- 🧠 **No AI required.** Perceptual hashing + Laplacian sharpness. No API keys, no cost.

> Status: being built by an agent harness. See `docs/PRD.md` and `docs/TASKS.md`.

## Quick start (after the build)
```bash
laravel migrate
laravel dev          # open http://127.0.0.1:8000
```
Release binary: build the frontend, then `cargo run --release`.

## How it was built
This repo includes the full agent harness used to build it with Claude Code:
`CLAUDE.md` (orchestrator), `.claude/agents/` (6 specialist agents), `.claude/commands/`
(`/build`, `/status`, `/resume`), `docs/PRD.md`, and `scripts/` for preflight/verify/smoke.

## License
MIT
