# Design

## The idea

Running several coding agents (or several streams of work) at once breaks down when they share
one checkout: they overwrite each other's files, branches and running dev servers. Task Switcher
gives each task its **own folder** and **its own terminals**, and gets out of the way:

- whatever runs in a terminal (an agent CLI, an editor, `yarn dev`) is your choice;
- for code, each repo in a task is a **git worktree** on one branch per task, so git itself
  tracks the work, and finishing a task is a git question ("is everything pushed?").

## Model

- **Task:** `{id, title, branch, folder, owned, repos[]}`, stored in
  `~/.task-switcher/registry.json` (overridable with `TS_HOME`).
  - **Scratch** (`owned: true`): the app creates `~/.task-switcher/tasks/<id>/` and may remove it.
  - **Folder** (`owned: false`): an existing folder you picked. The app never deletes it.
- **Repo in a task:** `git worktree add <folder>/<repo> -b task/<slug>-<id6> origin/<base>`.
  The base per repo comes from `origin/HEAD` (else `main`/`master`) and can be changed. Files
  listed in `envLinks` (default `.env.local`) are symlinked from the main clone. Nothing is
  installed: the repo panel shows the dependency state and offers the install command.
- **Workspace:** an optional folder holding your clones (`ts init`), needed only for code tasks.

## Done

`done_check` reports everything Done would refuse over, changing nothing. `done` proceeds only
when there's nothing to report, or when the caller decided:

1. **Uncommitted or unpushed work in a repo:** refused unless forced. Forcing never loses work:
   uncommitted changes (including deletions, renames, symlinks, binaries and exec bits) are
   snapshotted to `refs/tasks/<id>/<repo>` through a throwaway index, and a branch with
   unpushed commits is kept. A branch is deleted only if the app created it and it is pushed or
   merged into base.
2. **Files outside git in a scratch folder:** the caller picks **archive** (moved under
   `~/.task-switcher/archive/<id>/`) or **delete** (never follows symlinks out of the folder).
3. Then the task's terminals are hung up, the worktrees are removed, and the task is forgotten.

If creating a task fails partway (for example a branch is already checked out elsewhere), the
repos already set up are rolled back.

## Concurrency

The app and any number of `ts` processes share one registry. Every change takes a
cross-process lock, taken with an atomic `rename` and recording the owner's pid. A lock held by a
dead process is stolen safely; a live holder is waited for. Registry writes are atomic
(write + rename).

## Terminals

Each tab is a login shell (`$SHELL -l`) on a pty (`portable-pty`), started in the task folder
with `TS_TASK` set and the bundled `ts` first on `PATH`. The backend keeps 256 KB of scrollback
per terminal. A view attaches and receives the scrollback, then live output, in order. Status is
read without knowing the harness:

- **label:** the foreground process group's program (`claude`, `node`, `zsh`);
- **working:** output in the last 1.5 s;
- **needs input:** a bare BEL from the program (OSC title sequences, which also end in BEL,
  don't count).

Closing a tab hangs up both the shell's and the foreground job's process groups.

## Desktop app

Tauri 2 with the system webview; the release bundle is about 9 MB (17 MB universal). The page is
plain JavaScript with xterm.js and no build step. It calls a fixed set of Rust commands, which
are thin wrappers over `ts_core::service::Service`, the same code the tests drive. Terminal
output streams to the page over a Tauri channel per view.

Security: there's no server and no listening socket. The CSP is `script-src 'self'` and the
window has only `core:default` permissions, so the page can't touch the file system, run
commands or fetch URLs except through those commands. The page can open only a task's own folder
in Finder, never an arbitrary path.

## Testing

- `cargo test` drives the engine, the service and real ptys against throwaway git repos with
  bare origins: code tasks, plain and folder tasks, every Done rule, rollback, 10 tasks in
  threads, several `ts` processes at once, lock stealing, the CLI's JSON output and exit codes,
  and terminal behaviour (ordering, status, hang-up, 10 terminals at once, Unicode).
- `scripts/smoke-app.sh` runs the real app (debug build, `TS_SMOKE` set) against a throwaway
  `TS_HOME`. The page drives itself through every flow using the real backend.

## Not yet

Windows; terminals that survive quitting the app (tmux-style); code signing; a warning when
closing the window while terminals are running.
