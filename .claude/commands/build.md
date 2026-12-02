---
description: Run the autonomous BurstHunter build loop until the task board is done or blocked.
---
Follow the loop in `CLAUDE.md` exactly.

1. Read `docs/PROGRESS.md` (last 30 lines), `docs/TASKS.md`, `docs/DECISIONS.md`, `docs/BLOCKERS.md`.
2. If nothing is done yet, start with T0.1.
3. Work task by task via subagents. Commit after each passed task.
4. Do not stop to ask questions. Log decisions. Park real blockers and continue.
5. Stop only when every task is `[x]` or `[!]`. Then print a short final summary: done count, blocked count, how to run the app, and what Lax must do by hand (see BLOCKERS.md and MANUAL_TESTS.md).

$ARGUMENTS
