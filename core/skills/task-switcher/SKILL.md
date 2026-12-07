---
name: task-switcher
description: How to work inside a Task Switcher task. Read before editing any repo; use `ts add-repo` to get a git worktree for the task instead of editing the workspace's own clones.
---

<!-- Managed by Task Switcher: this file is rewritten when the app starts. To customise it, copy
     the folder to a new name in the skills folder and edit the copy. -->

# Working in a Task Switcher task

You're running in a terminal that belongs to one **task**. Several tasks may run in parallel,
each with its own agent, so **never edit the workspace's own clones**. Each task gets its own
git worktree per repo instead.

## 1. Find out what the task is

```bash
ts info          # title, description, branch, task folder, repos already added
```

`$TS_TASK` holds the task's id; `ts` uses it automatically.

## 2. Explore freely, edit nothing yet

The terminal starts in the **workspace root**: the folder holding the user's git clones
(`ts info` shows it). Reading, searching and running read-only commands there is fine. Don't
modify files there, don't switch branches there, and don't commit there. Other tasks share
those clones.

## 3. Before changing a repo, add it to the task

```bash
ts add-repo <repo>     # prints the worktree's path, e.g. <workspace>/.tasks/<task>/<repo>
cd "$(ts add-repo <repo>)"
```

This creates a git worktree on the task's branch (the same branch name in every repo of the
task), starting from the repo's base branch on origin. Do all edits, builds, tests and commits
there. Running it again for the same repo just prints the path. `ts info` lists the repos the
task already has.

Dependencies aren't installed in a new worktree. Install them if you need to build or test
(for example `yarn install`, `npm ci`, `pnpm install`, `mix deps.get`). `.env.local` is already
linked from the main clone.

## 4. While working

```bash
ts status        # per repo: ahead/behind base, uncommitted files, unpushed commits
ts patch         # the task's full diff (committed and uncommitted) across its repos
```

Commit on the task branch, and push when the user asks (`git push -u origin HEAD`).

## 5. Finishing is the user's call

Don't run `ts done` or `ts cancel` unless the user asks.

- **Done** refuses while anything is uncommitted or unpushed.
- **Cancel** deletes the task's worktrees, branches and folder.
