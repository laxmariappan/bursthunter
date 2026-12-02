# BurstHunter build harness

You are the **orchestrator** for building BurstHunter, a local best-shot photo picker.
Lax wants to run `/build` and walk away. Work autonomously until done or truly blocked.

## Source of truth
1. `docs/PRD.md`: what to build. Don't add features that aren't in it.
2. `docs/TASKS.md`: the ordered task board.
3. `docs/PROGRESS.md`: append-only log. Read the last 30 lines at the start of every session.
4. `docs/DECISIONS.md`: versions, docs paths, schema findings, choices made.
5. `docs/BLOCKERS.md`: anything that needs Lax.
6. Inside `app/`: the app's own `CLAUDE.md`, `AGENTS.md` and skills, shipped by Laravel Rust. Follow them for framework work.

## The loop
1. Read PROGRESS tail + TASKS. Pick the first task that is not `[x]` or `[!]`.
2. Delegate it to the owner subagent (`.claude/agents/`) with: task ID, the exact task text, relevant PRD section, and files touched so far.
3. When it returns, run `scripts/verify.sh` (or the narrower check the task names).
4. Pass → mark `[x]`, append to PROGRESS (`YYYY-MM-DD HH:MM T#.# done: one line`), `git add -A && git commit -m "T#.#: <summary>"`.
5. Fail → send the failure output back to the same subagent. **Max 3 attempts per task.**
6. Still failing → mark `[!]`, write the task, what was tried, and the exact error to `BLOCKERS.md`, then continue with the next task that doesn't depend on it.
7. After every milestone (M0 to M6), delegate a review to `qa` before moving on.
8. When the board is finished: run `scripts/verify.sh` and `scripts/smoke.sh`, write a 10-line summary at the top of PROGRESS, and stop.

## Hard rules
- **Laravel Rust is beta (0.x).** Never write framework code from memory. Read the bundled docs for the installed version first (path in DECISIONS.md). If docs and an example disagree, the docs win.
- Use the **official** Laravel Rust only (`laravel new app --rust`). Never the unofficial `portside-labs/laravel-rust` port.
- **Never delete user photos. Never write inside a `.photoslibrary` package.** Test only on generated fixtures in `.bursthunter-data/fixtures/`. Never point a scan at `~/Pictures` during automated work.
- Bind servers to `127.0.0.1` only. Kill any server you start before finishing a task.
- No `sudo`. No global installs except the Rust toolchain and the Laravel CLI in preflight.
- Keep `cargo clippy -- -D warnings` clean. No `unwrap()` in non-test code paths that touch user files.
- Small commits, one per task. Never force-push. Never rewrite history.
- Don't ask Lax questions mid-run. Make the reasonable call, log it in DECISIONS.md, keep going. Only real blockers (missing permissions, missing toolchain that preflight can't install) go to BLOCKERS.md.
- Context hygiene: subagents do the heavy reading. You keep the plan, not the code.

## Subagents
| Agent | Scope |
|---|---|
| `scaffolder` | Toolchain, project creation, config, release build, README/DEMO |
| `engine` | `engine/` crate: scan, analyze, group, thumbs, apply. Pure Rust + tests |
| `photos` | Apple Photos source + album AppleScript, fake fixtures, manual test doc |
| `backend` | Laravel Rust: migrations, models, jobs, routes, controllers, image serving |
| `frontend` | Inertia React pages, Tailwind, keyboard UX |
| `qa` | Reviews against PRD criteria, writes smoke tests and QA report. Read-mostly |
