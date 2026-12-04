# Task Switcher

A small macOS desktop app for running **many tasks in parallel**, each in its own folder with its
own terminals. In those terminals you use whatever you like: Claude Code, Codex, Kiro, aider, or
a plain shell. The app doesn't care which harness you use and never talks to one.

A task can be:

- **a code task:** one git worktree per repo, all on the same branch, created from each repo's
  base branch;
- **anything else** (notes, research, a document): no repos at all. Repos can be added later.

```
~/.task-switcher/tasks/<task>/          ← a scratch task: the app made it, Done removes it
~/Documents/report/                     ← a folder task: your folder, never deleted
   …either can hold   /web              ← git worktree on task/<slug>-<id>, .env.local linked
                      /api              ← same branch in each repo of the task
```

**Done is safe.** It refuses while any repo has uncommitted or unpushed work, and asks again. If
you choose "Remove anyway", the work is still kept in git: unpushed commits stay on their branch
and uncommitted changes are saved under `refs/tasks/…`. For files outside git in a scratch
folder, it asks whether to archive or delete them. It never removes a folder you picked yourself.

**Local only.** The app opens no ports and makes no network requests. The window talks to its
Rust backend over Tauri's in-process IPC under a strict CSP. Network access only happens when you
(or your harness) run something like `git push` in a terminal.

## Install

Requires macOS 11 or later. Build it yourself (see below), then copy `Task Switcher.app` to
`/Applications`. The app isn't code-signed, so macOS blocks the first launch: right-click the
app → **Open** → **Open**, or run:

```bash
xattr -dr com.apple.quarantine "/Applications/Task Switcher.app"
```

The `ts` command-line tool is bundled inside the app and is on PATH in every app terminal. To
use it in other terminals too, add this to `~/.zshrc`:

```bash
export PATH="/Applications/Task Switcher.app/Contents/MacOS:$PATH"
```

## Use

1. **New task.** Give it a title. Optionally pick repos, or pick an existing folder to work in.
2. A terminal opens in the task's folder. Start your harness, or work by hand. Open more tabs as
   needed, for example one for `yarn dev`.
3. **Changes** shows the task's diff across its repos: committed, uncommitted, or both, in
   unified or split view.
4. **Done** when finished.

Plain tasks need no setup. For code tasks, click **Attach repos…** once and pick the folder that
holds your git clones. Each repo's base branch is detected from `origin/HEAD`; change it with
`ts base <repo> <branch>`. `.env.local` is symlinked from your clone into each worktree.
Dependencies aren't installed automatically: the repo panel shows whether a task needs
`yarn install`, `npm install`, `pnpm install` or `mix deps.get`, and runs it in a terminal tab.

## The CLI

Inside an app terminal, `ts` already knows the current task (`$TS_TASK`, or the folder you're in).

```bash
ts init ~/code                               # attach the folder holding your repos (code tasks only)
ts new "fix login" --repo web                # code task in a scratch folder
ts new "Q3 report"                           # plain task, no repos
ts new "contract review" --folder ~/Documents/contract   # work in a folder you already have
ts add-repo api                              # add a repo to the current task
ts list | ts status | ts patch | ts check    # check = what done would ask about
ts done [--force] [--archive | --delete]
```

Add `--json` for machine-readable output. Exit code 2 means the tool refused; 1 means an error.
State lives in `~/.task-switcher`. Set `TS_HOME` to use a different place, for example to try
the tool out.

## Build

Needs Rust (stable), git, and Node/npm (for the Tauri CLI only; there's no Node at runtime).

```bash
scripts/build-app.sh            # this Mac's architecture → target/release/bundle/macos/
scripts/build-app.sh universal  # Intel + Apple Silicon → target/universal-apple-darwin/release/bundle/macos/
                                # (rustup target add aarch64-apple-darwin x86_64-apple-darwin)
bin/ts app                      # open the installed app, or the build
```

## Test

```bash
cargo test                      # 53 tests, ~30 s; temp folders only, your git config ignored
scripts/smoke-app.sh            # the real app clicks through every flow itself (a window opens)
```

The tests cover code tasks, plain and folder tasks, every Done rule, many tasks and `ts`
processes at once, the CLI, and real terminals.

## Layout

| Path | What |
|---|---|
| `core/src/engine.rs` | Tasks, worktrees, status, patches, `done` and its safety rules, the cross-process lock. |
| `core/src/term.rs` | Terminals: a login shell per tab on a pty, with scrollback and status. |
| `core/src/service.rs` | Everything the app does, as plain Rust calls. |
| `core/src/main.rs` | The `ts` CLI. |
| `core/tests/` | Scenario tests. |
| `desktop/` | The Tauri app: `src/main.rs` (commands) and `ui/` (plain JS + xterm.js, no build step). |
| `scripts/` | App build and the in-app smoke test. |
| `docs/DESIGN.md` | How it works and why. |

## Status

macOS only for now. Windows is planned; the terminal layer (`portable-pty`) already supports it.
Terminals don't yet survive quitting the app.

## License

[MIT](LICENSE). Bundles [xterm.js](https://xtermjs.org) (MIT, `desktop/ui/vendor/LICENSE-xterm`).
