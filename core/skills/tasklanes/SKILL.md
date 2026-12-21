---
name: tasklanes
description: How to work inside a Tasklanes task. Read before editing any repo; use `tl add-repo` to get a git worktree for the task instead of editing the workspace's own clones.
---

<!-- Managed by Tasklanes: this file is rewritten when the app starts. To customise it, copy
     the folder to a new name in the skills folder and edit the copy. -->

# Working in a Tasklanes task

You're running in a terminal that belongs to one **task**. Several tasks may run in parallel,
each with its own agent, so **never edit the workspace's own clones**. Each task gets its own
git worktree per repo instead.

## 1. Find out what the task is

```bash
tl info          # title, description, branch, task folder, repos already added
```

`$TL_TASK` holds the task's id; `tl` uses it automatically.

If the workspace root has an `AGENTS.md` (or `CLAUDE.md`), `tl info` shows it as `notes`.
**Read it before anything else**: the user wrote it to say what each repo is for and how they
fit together, which is how you know which repos this task touches.

## 2. Explore freely, edit nothing yet

The terminal starts in the **workspace root**: the folder holding the user's git clones
(`tl info` shows it). Reading, searching and running read-only commands there is fine. Don't
modify files there, don't switch branches there, and don't commit there. Other tasks share
those clones.

## 3. Before changing a repo, add it to the task

```bash
tl add-repo <repo>     # prints the worktree's path, e.g. <workspace>/.tasks/<task>/<repo>
cd "$(tl add-repo <repo>)"
```

This creates a git worktree on the task's branch (the same branch name in every repo of the
task), starting from the repo's base branch on origin. If the work targets another branch (a fix
for `main` in a repo whose base is `candidate`), say so up front: `tl add-repo <repo> --base main`
cuts the branch from it and the diff and status compare against it. Do all edits, builds, tests
and commits there. Running it again for the same repo just prints the path. `tl info` lists the repos the
task already has.

The app's Task details panel picks the repo up as soon as `tl add-repo` runs: there's no button for
the user to press. If you ever make a worktree yourself (`git worktree add`), put it on the
task's branch (`tl info` shows it) and the app adopts it within a few seconds. Prefer
`tl add-repo`, though: it also links `.env.local` and the agent files.

If an edit is refused because the file is "in the main clone", that's `tl guard` (a hook the
user may have set up): don't retry it. Add the repo to the task and make the same change in the
worktree.

Dependencies aren't installed in a new worktree. Install them if you need to build or test
(for example `yarn install`, `npm ci`, `pnpm install`, `mix deps.get`). `.env.local` is already
linked from the main clone.

## 4. While working

```bash
tl status        # per repo: ahead/behind its base, uncommitted files, unpushed commits
tl patch         # the task's full diff (committed and uncommitted) across its repos
```

`tl status` and `tl patch` fetch the base branch first (at most every 2 minutes). If a line ends with
`couldn't update: …`, the diff is measured against an older copy of the base; say so rather than trust it.

Commit on the task branch, and push when the user asks (`git push -u origin HEAD`).

## 5. Keep the task's summary current

The user glances at many tasks at once. Each one shows a short summary that you write:

```bash
tl summary "Moves the export to a background job (api, web).
Done: job, queue config, API endpoint and its tests.
Pending: progress bar in web; docs.
Blocked on: nothing."
```

- At most 5 lines (600 characters), plain text: what the task is doing, what's done, what's
  pending, and anything waiting on the user.
- Write it once you know what the task involves. Rewrite it after each milestone (a commit, a
  finished step, a question for the user) and before you stop. It replaces the last one.
- `tl info` shows the current summary and the task's time: read it when you pick up a task.
- When the task finishes, its last summary goes into the user's history of finished tasks, so
  before you stop, leave one that says what was done.

### Let the user resume your conversation

Add `--resume "<command>"` with the shell command that reopens **this** conversation. The
Summary shows a "Resume with agent" button that opens a terminal in the workspace and runs it.
One line of plain words (no quotes, `;`, `&`, `|`, `$` or other shell syntax: `tl` refuses them), no secrets. Pass it every time you write the summary:

- Claude Code: `--resume "claude --resume $CLAUDE_CODE_SESSION_ID"` (the variable holds the
  session id; if it's empty, leave `--resume` out rather than guess).
- Other agents: their own resume command with this session's id (for example
  `codex resume <id>`), only if you can read the id for certain.

```bash
tl summary "Moves the export to a background job.
Done: job, queue.
Pending: docs." --resume "claude --resume $CLAUDE_CODE_SESSION_ID"
```

## 6. Finishing is the user's call

Don't run `tl done` or `tl cancel` unless the user asks.

- **Done** refuses while anything is uncommitted or unpushed.
- **Cancel** deletes the task's worktrees, branches and folder.
