<img src="brand/tasklanes-icon.svg" width="96" alt="Tasklanes icon">

# Tasklanes

**[Website and live demo](https://abhishekthorat.github.io/tasklanes/)** ·
**[Download for macOS](https://github.com/AbhishekThorat/tasklanes/releases/latest/download/Tasklanes-mac-universal.zip)** (5 MB)

[![The Tasklanes app: two tasks side by side, one showing its diff in split view](docs/demo-poster.jpg)](https://abhishekthorat.github.io/tasklanes/#video)

▶ **[Watch the 75-second demo](https://abhishekthorat.github.io/tasklanes/#video)**: the real
app, with a scripted stand-in for the agent.

A small macOS desktop app (5 MB download, 12 MB installed, no Electron) for running **many tasks in parallel**, each in its own folder with its
own terminals. In those terminals you use whatever you like: Claude Code, Codex, Kiro, aider, or
a plain shell. The app doesn't care which harness you use and never talks to one.

You pick a **workspace** once: the folder holding your git clones. A task is just a title and an
optional description. Its terminals start in the workspace root, so you (or your agent) can look
around first. When it's clear which repos the task touches, `tl add-repo <repo>` makes a git
worktree for it, on the task's own branch:

```
~/code/                                 ← your workspace: main clones, left alone
   web/  api/  infra/
   .tasks/fix-login-3f9a2c/             ← the task's folder (git-ignored, made on demand)
      web/                              ← git worktree on task/fix-login-3f9a2c, .env.local linked
      api/                              ← same branch in each repo of the task
```

The Repos section of the Task details panel fills itself: a repo appears as soon as the task gets a worktree, whether
`tl add-repo` made it or an agent ran `git worktree add` on the task's branch. There's no button
to press.

A task needs no repos at all (notes, research, a document), and can be pointed at any folder of
yours with **Work in folder…**.

**Workspace notes.** Put an `AGENTS.md` in the workspace root saying what each repo is for and
how they connect. `tl info` points the agent to it, and the built-in skill tells it to read it
first, so it knows which repos a task touches. See
[Keep agents in worktrees](#keep-agents-in-worktrees) for a starting point.

**At a glance.** Each task's dot is the most urgent state of its terminals: **red** when one
needs you (the program rang the terminal bell), **yellow** while one is working (printing),
**green** when they are quiet (a filled dot: a program waiting; a ring: a bare shell). Each card
shows how long the task has been **open** (since it was made, less parked time). The **Task details**
panel on the right has two sections you can fold: **Summary, time & description** (folded at first; its heading shows
the open time. Inside: open and **working** time, the
latter counted while a program in its terminals prints and the app runs; where terminals start;
the description; the agent's **summary**: up to 5 lines on what the task is doing, what's done
and what's pending, which the built-in skill asks the agent to keep current with `tl summary`)
and **Repos** (one card per worktree). The header above the terminal stays one line: title,
branch and actions.
If the agent also said which agent it is and its session (`tl summary "…" --agent claude --session <id>`),
the summary shows a **Resume with agent** button: it opens a terminal in the task's start folder
(the workspace by default) and runs **your** resume command for that agent, shown as text first,
so you pick the conversation up where it stopped. The agent supplies only the session id; the
command comes from your templates, so an agent can't make the button run anything else.
Built in: `claude --resume {session}`, `codex resume {session}` and
`kiro-cli chat --resume-id {session}`. `tl agents` lists them; to add an agent or change one,
edit `~/.tasklanes/agents.json` (an empty string removes one):

```json
{ "resume": { "aider": "aider --restore={session}", "claude": "claude -r {session}" } }
```
Time and summary belong to the task: Done and Cancel remove them with it, after writing one
line to the **History**.

**History.** The **History** button lists every finished task, newest first: title, done or
cancelled, when it ended, time open and working, repos, the last summary and the description,
with totals and **Copy as CSV** (for a timesheet, say). It's kept in
`~/.tasklanes/history.jsonl` on this Mac only, like everything else Tasklanes stores: nothing is
ever sent anywhere. `tl history` prints it; **Clear history…** or `tl history --clear --yes`
deletes it.

**Order.** Drag a task up or down the list to set your own sequence; new tasks join at the
bottom. The order is kept until the task is Done or Cancelled, through restarts and parking.
Dragging stays within the active or the parked group, so it never parks or resumes a task.

**Park.** Set a task aside without finishing it: **Park** closes its terminals (asking first if
something is still running) and moves it to a folded "Parked" group at the bottom of the list.
Worktrees, branches and uncommitted work stay as they are. **Resume** opens a fresh terminal in
the task; `claude --continue` (or your harness's equivalent) picks up the last conversation.

**Skills.** Markdown instructions any harness can follow, kept in `~/.tasklanes/skills`.
Click one, or drag it onto a terminal, and the app types `Read and follow the skill in <path>` at
the prompt (no Enter). The built-in `tasklanes` skill teaches an agent this workflow:
`tl info`, explore read-only, then `cd "$(tl add-repo <repo>)"` and work only there. If a main
clone gets uncommitted changes while tasks are open, the app shows a warning.

**Fresh base.** Before showing a diff, and on Done, Tasklanes runs `git fetch origin <base>` in the repo's
main clone (no prompts, 15 s limit, at most every 2 minutes; Refresh and Done always fetch), so a merged
branch shows no diff. If the fetch fails, the repo card shows the base's date and the reason.

**Two ways to finish.** **Done** is safe: it refuses while any repo has uncommitted or unpushed work, and asks again. If
you choose "Remove anyway", the work is still kept in git: unpushed commits stay on their branch
and uncommitted changes are saved under `refs/tasks/…`. For files outside git in a scratch
folder, it asks whether to archive or delete them. It never removes a folder you picked yourself.
**Cancel task** is for work you're throwing away: after one confirmation that lists what will be
lost, it removes the task's worktrees, the local branches the app created, and its folder. It
never touches remote branches, branches that existed before, or your own folders.

**Local only.** The app opens no ports and makes no network requests. The window talks to its
Rust backend over Tauri's in-process IPC under a strict CSP. Network access only happens when you
(or your harness) run something like `git push` in a terminal.

## Install

Requires macOS 11 or later (Intel or Apple Silicon). Either download the app, or build it from
source; building it yourself takes a few minutes and avoids the unsigned-app warning.

### Download

1. [Download the latest release](https://github.com/AbhishekThorat/tasklanes/releases/latest/download/Tasklanes-mac-universal.zip),
   unzip it and move `Tasklanes.app` to `/Applications`.
2. The app isn't code-signed yet, so macOS blocks the first launch. Open **System Settings →
   Privacy & Security** and click **Open Anyway** (on macOS 14 and earlier you can instead
   right-click the app → **Open** → **Open**), or run:

   ```bash
   xattr -dr com.apple.quarantine "/Applications/Tasklanes.app"
   ```

**Checking a download (optional).** Every release is built by this repository's
[release workflow](.github/workflows/release.yml) from a commit on `main`, never on someone's
laptop. To confirm your copy is that build, compare its checksum with the release's `.sha256`
file, and check its signed build provenance with the [GitHub CLI](https://cli.github.com):

```bash
shasum -a 256 Tasklanes-mac-universal.zip
gh attestation verify Tasklanes-mac-universal.zip -R AbhishekThorat/tasklanes
```

The second command shows the repository, workflow and commit the zip was built from, and fails
if the file was changed after the build.

### Build from source

You need:

- **Xcode Command Line Tools:** `xcode-select --install`
- **Rust** (stable), via [rustup](https://rustup.rs)
- **Node.js 18 or later** with npm. It's only used to run the Tauri build tool; nothing in the
  app runs on Node.

About 3 GB of free disk for the build, and 5–10 minutes the first time.

```bash
git clone https://github.com/AbhishekThorat/tasklanes
cd tasklanes
cargo test --locked -p tasklanes   # optional: 69 tests, about 30 seconds
scripts/build-app.sh               # builds for this Mac's chip
ditto target/release/bundle/macos/Tasklanes.app /Applications/Tasklanes.app
```

The build only uses the exact dependency versions in `Cargo.lock` and
`desktop/package-lock.json`. An app you build yourself isn't quarantined, so it opens without
the warning. To update later, `git pull` and run the last two commands again (quit Tasklanes
first; that ends its terminals). `scripts/build-app.sh universal` builds for both Intel and
Apple Silicon, after `rustup target add x86_64-apple-darwin aarch64-apple-darwin`.

### The `tl` command

The `tl` command-line tool is bundled inside the app and is on PATH in every app terminal. To
use it in other terminals too, add this to `~/.zshrc`:

```bash
export PATH="/Applications/Tasklanes.app/Contents/MacOS:$PATH"
```

## Use

1. **Workspace…** (top bar), once: pick the folder that holds your git clones.
2. **New task:** a title and an optional description.
3. A terminal opens in the workspace root. Start your harness (drop the `tasklanes` skill on
   it), or work by hand. Repos appear on the right as `tl add-repo` adds them. Open more tabs
   as needed, for example one for `yarn dev`: **Terminal here** on a repo card opens one in that
   repo's worktree, and clicking its folder copies the path.
4. **Changes** shows the task's diff across its repos: committed, uncommitted, or both, in
   unified or split view. **⤢** (or ⌘⇧F) gives the terminal the whole window.
5. **Park** a task you'll come back to; **Done** when finished, or **Cancel task** to throw
   it away.

Shortcuts (also in the menu bar): ⌘T or ⌃T new terminal in the current task · ⌘W close it
(asks first if a program is still running) · ⌃Tab / ⌃⇧Tab, ⌘⇧] / ⌘⇧[ or ⌘⌥→ / ⌘⌥← next /
previous tab · ⌘1…⌘9 that terminal · ⌘⌥↓ / ⌘⌥↑ next / previous task · ⌘N new task ·
⌘⇧D Changes · ⌘⇧F side panels.

Quitting (⌘Q, the close button, ⌘⇧W, Quit in the Dock, logging out) stops everything running
in the terminals, so if any are open Tasklanes first lists them, task by task, and what each is
doing. Tasks, worktrees, branches and files are always kept.

 Each repo's base branch is detected from `origin/HEAD`; change it with
`tl base <repo> <branch>`, or for one task with `tl add-repo <repo> --base <branch>`. Without
that, a task's diff is taken against whichever long-lived branch (`main`, `develop`, `candidate`,
…) its branch is closest to, so a branch that was moved onto `main` shows only its own commits;
the repo card names the branch. Files that live only in your clone are symlinked into each
worktree: `.env.local`, plus your agent files `CLAUDE.local.md`, `AGENTS.local.md` and
`.claude/settings.local.json`, so every task keeps your personal instructions and "always
allow" permissions (and a permission granted in one task applies to all). If a harness replaces
a link with its own copy, Done archives that copy.
Dependencies aren't installed automatically: the repo panel shows whether a task needs
`yarn install`, `npm install`, `pnpm install` or `mix deps.get`, and runs it in a terminal tab.

## Keep agents in worktrees

The skill only helps if the agent gets it. Two small files in the workspace root make sure every
agent knows the rule, even one started outside Tasklanes, and a hook enforces it for Claude Code.

**1. `AGENTS.md`** in the workspace root (Codex, Kiro and most harnesses read it; it's also where
your notes on the repos go):

```markdown
# Workspace

Each folder below is a main git clone that several tasks share.

## Never edit the main clones directly
- Before changing a repo: if `$TL_TASK` is set, run `tl info`, then `cd "$(tl add-repo <repo>)"`
  and work only in that worktree.
- If `$TL_TASK` isn't set, you're not in a Tasklanes task: stop and ask before editing a repo.
  Offer to create one (`tl new "<title>"`), then `tl add-repo <task-id> <repo>`.

## Repos
| Repo | What it is | Run / test |
|---|---|---|
| web | the customer app | `yarn dev`, `yarn test` |
| api | its backend | `mix test` |
```

**2. `CLAUDE.md`** next to it, so Claude Code (which reads `CLAUDE.md`, not `AGENTS.md`) loads the
same file. It needs one line:

```markdown
@AGENTS.md
```

**3. A Claude Code hook**, in `<workspace>/.claude/settings.json`. `tl guard` checks every edit:
a file in a main clone is refused inside a task (the agent is told to use `tl add-repo`) and
needs your OK outside one. Worktrees, the files Tasklanes links into them, and anything outside
the clones pass untouched.

```json
{
  "hooks": {
    "PreToolUse": [{
      "matcher": "Edit|Write|MultiEdit|NotebookEdit",
      "hooks": [{ "type": "command",
                  "command": "/Applications/Tasklanes.app/Contents/MacOS/tl guard 2>/dev/null || true" }]
    }]
  }
}
```

Project settings apply when Claude Code starts in the workspace root, which is where task
terminals start. To cover sessions started anywhere, put the same hook in
`~/.claude/settings.json`: `tl guard` stays silent outside your workspace. The hook covers
Claude Code's edit tools, not shell commands; the app's warning banner catches the rest.

## The CLI

Inside an app terminal, `tl` already knows the current task (`$TL_TASK`, or the folder you're in).

```bash
tl workspace ~/code                          # the folder holding your clones (again: re-scan)
tl new "fix login" --desc "500 on SSO callback"   # a task; terminals start in the workspace
tl info                                      # the task's brief, time, summary, folders, repos
tl summary "Doing X. Done: a. Pending: b."   # the task's summary in the app (≤ 5 lines; - = stdin)
tl summary "…" --agent claude --session <id>   # also adds the app's "Resume with agent" button
tl agents                                    # each agent's resume command (~/.tasklanes/agents.json)
cd "$(tl add-repo web)"                      # a worktree for the current task; prints its path
tl add-repo web --base main                  # cut from and compare with main, not web's base
tl new "contract review" --folder ~/Documents/contract   # work in a folder you already have
tl cwd ~/Documents/notes | tl cwd --reset    # where the task's new terminals start
tl list | tl status | tl patch | tl check    # check = what done would ask about
tl done [--force] [--archive | --delete]
tl cancel --yes                              # throw the task away (without --yes: what would go)
tl history [--limit n]                       # finished tasks: outcome, time, summary
tl history --clear --yes                     # forget them
tl skills
tl guard                                     # Claude Code hook: stops edits to main clones
```

Add `--json` for machine-readable output. Exit code 2 means the tool refused; 1 means an error.
State lives in `~/.tasklanes`. Set `TL_HOME` to use a different place, for example to try
the tool out.

## Build

Prerequisites are listed under [Build from source](#build-from-source).

```bash
scripts/build-app.sh            # this Mac's architecture → target/release/bundle/macos/
scripts/build-app.sh universal  # Intel + Apple Silicon → target/universal-apple-darwin/release/bundle/macos/
                                # (rustup target add aarch64-apple-darwin x86_64-apple-darwin)
bin/tl app                      # open the installed app, or the build
```

The release build is tuned for size (full LTO, `opt-level = "s"`). `scripts/app-size.sh <app>`
prints the download and installed sizes; CI runs it on every push and fails when the zip
outgrows its budget (4 MiB for one architecture, 7 MiB for the universal release).

To publish a release, bump `version` in `desktop/tauri.conf.json` and both `Cargo.toml` files,
merge that to `main`, then push a matching tag. The release workflow waits for the maintainer's
approval, refuses tags whose commit isn't on `main`, runs the tests, builds the universal app,
attests its provenance, and attaches the zip and its checksum:

```bash
git tag v0.5.0 && git push origin v0.5.0
```

Building and installing from source is covered under [Install](#build-from-source).

## Test

```bash
cargo test                      # 69 tests, ~30 s; temp folders only, your git config ignored
scripts/smoke-app.sh            # the real app clicks through every flow itself (a window opens)
```

The tests cover code tasks, plain and folder tasks, every Done rule, many tasks and `tl`
processes at once, the CLI, and real terminals.

## Layout

| Path | What |
|---|---|
| `core/src/engine.rs` | Tasks, worktrees, status, patches, `done` and its safety rules, the cross-process lock. |
| `core/src/skills.rs`, `core/skills/` | Skills folder and the built-in `tasklanes` skill. |
| `core/src/term.rs` | Terminals: a login shell per tab on a pty, with scrollback and status. |
| `core/src/service.rs` | Everything the app does, as plain Rust calls. |
| `core/src/main.rs` | The `tl` CLI. |
| `core/tests/` | Scenario tests. |
| `desktop/` | The Tauri app: `src/main.rs` (commands) and `ui/` (plain JS + xterm.js, no build step). |
| `scripts/` | App build, the in-app smoke test, and the third-party notices generator. |
| `brand/` | The icon: `tasklanes-icon.svg` (master, app icon) and `tasklanes-icon-small.svg` (favicon). |
| `docs/DESIGN.md` | How it works and why. |
| `docs/index.html`, `site.*` | The website and its in-browser demo (GitHub Pages, from `docs/`). |

## Status

macOS only for now. Windows is planned; the terminal layer (`portable-pty`) already supports it.
Terminals don't yet survive quitting the app.

## Contributing

Contributions are welcome: bug reports, harness status fixes, docs, and Windows support. See
[CONTRIBUTING.md](CONTRIBUTING.md). Security issues go through private reporting; see
[SECURITY.md](SECURITY.md).

## Credits

Tasklanes is built on [Tauri](https://tauri.app), [xterm.js](https://xtermjs.org),
[portable-pty](https://github.com/wezterm/wezterm) (from WezTerm) and about 240 other open-source
components. Every component shipped in the app is listed with its licence and full licence text
in [THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md), which is also bundled inside
`Tasklanes.app/Contents/Resources`. Regenerate it with `python3 scripts/third-party-notices.py`
after changing dependencies.

The Tasklanes icon (`brand/`) is original artwork, released under the same MIT licence.

## License

[MIT](LICENSE). Bundles [xterm.js](https://xtermjs.org) (MIT, `desktop/ui/vendor/LICENSE-xterm`).
