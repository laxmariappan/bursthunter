# Start here (Lax)

> The app is now built: to run it, see [README.md](README.md). Below is how the harness was first started. In
> this repository, skip steps 1 to 3.

You don't write code. The agents do. You do 4 things.

## 1. Put this folder where you want the repo
Unzip it, rename the folder to your repo name, then open a terminal there:
```bash
cd ~/Projects/bursthunter     # or whatever you named it
git init && git add -A && git commit -m "Agent harness + PRD"
```

## 2. Open it in Claude Code
- **Claude desktop app:** open the Code tab → choose this folder.
- **Or terminal:** run `claude` inside the folder.

The `.claude/settings.json` here pre-approves safe commands (cargo, npm, git, laravel…)
and blocks some dangerous ones (sudo, force-push, and the Edit/Write tools on ~/Pictures; this does not
cover shell commands).

## 3. Paste this as your first message
```
/build
```
That's it. It runs preflight, scaffolds Laravel Rust, builds the engine, the Apple Photos
source, the backend and the UI, testing and committing after every task.

Optional extras while it runs:
- `/status` shows where it is, without changing anything.
- `/resume` continues after you fix something in `docs/BLOCKERS.md`.

## 4. The only things you may need to do by hand
- Approve a permission prompt the first time a new kind of command runs (if any slips through).
- If preflight can't install something (e.g. Node), install it and type `/resume`.
- At the end, run the checks in `docs/MANUAL_TESTS.md` on your real Mac:
  give **Full Disk Access** (to read Photos) and allow **Automation → Photos** (to create albums).

## Tips
- Long build. If Claude Code's context fills up, just type `/build` again. Progress lives
  in `docs/PROGRESS.md`, `docs/TASKS.md` and git, so it picks up where it left off.
- Want it fully hands-off? Start Claude Code with auto-approve for this folder only
  (e.g. `claude --permission-mode acceptEdits`), and keep the deny list in settings.json.
- To rename the project later: search and replace `BurstHunter`/`bursthunter` across the repo.
