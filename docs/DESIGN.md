# Design

## The idea

Running several coding agents (or several streams of work) at once breaks down when they share
one checkout: they overwrite each other's files, branches and running dev servers. Tasklanes
gives each task its **own folder** and **its own terminals**, and gets out of the way:

- whatever runs in a terminal (an agent CLI, an editor, `yarn dev`) is your choice;
- for code, each repo in a task is a **git worktree** on one branch per task, so git itself
  tracks the work, and finishing a task is a git question ("is everything pushed?").

## Model

- **Task:** `{id, title, description?, branch, folder, owned, cwd?, parked?, parkedSince?,
  parkedMs?, workMs?, summary?, summaryAt?, repos[]}`, stored in
  `~/.tasklanes/registry.json` (overridable with `TL_HOME`).
  - **Scratch** (`owned: true`): the app creates `<workspace>/.tasks/<slug>-<id6>/` (with a
    `.gitignore` of `*`), or `~/.tasklanes/tasks/<id>/` when no workspace is set, and may
    remove it.
  - **Folder** (`owned: false`): an existing folder you picked. The app never deletes it.
- **Repo in a task:** `git worktree add <folder>/<repo> -b task/<slug>-<id6> origin/<base>`.
  The base per repo comes from `origin/HEAD` (else `main`/`master`) and can be changed;
  `tl add-repo --base <b>` sets one for that task only. Otherwise a task's repo is measured (diff,
  ahead/behind, Remove's "no commits" check) against whichever of its base and the usual
  long-lived branches (`main`, `master`, `develop`, `candidate`, `release`, `staging`) the branch is
  closest to, so a branch an agent moved onto `main` shows its own commits, not everything `main`
  has that the base lacks. Unpushed means on no branch of origin's. Before a diff or status the base is fetched into the main
  clone (`git fetch origin <base>`, no prompts, 15 s limit, at most every 2 minutes per repo, always
  on Refresh and Done); only `refs/remotes/origin/<base>` changes. Results are kept in
  `~/.tasklanes/fetch.json`. If a fetch fails, the old copy is used and the repo card (and `tl status`)
  says so, with git's reason. A task whose worktree folder was deleted by hand is judged from its
  branch in the main clone, so Done can still finish it. Files
  listed in `envLinks` (default `.env.local`), plus the uncommitted agent files
  `CLAUDE.local.md`, `AGENTS.local.md` and `.claude/settings.local.json`, are symlinked from the
  main clone (parent folders created as needed) and hidden from status. A harness that replaces a
  link with a real file gets that copy archived at Done; the clone's own file is never touched. Nothing is
  installed: the Repos section of Task details shows the dependency state and offers the install command.
- **Workspace:** the folder holding your clones (`tl workspace`). Terminals start there (or in
  the task's `cwd`, or its folder for folder tasks), so a harness can explore before choosing
  repos. Switching to a different workspace is refused while tasks have repos. Only clones
  count as repos: a linked worktree sitting in the workspace (its `.git` is a file) is skipped,
  since it shares its clone's worktrees and would bring the clone's task worktrees in twice.
- **Bridge to harnesses:** there's no API between the app and an agent. The built-in skill
  (`~/.tasklanes/skills/tasklanes/SKILL.md`, rewritten at startup) tells any harness to
  run `tl info`, explore read-only, then `cd "$(tl add-repo <repo>)"`. As a guard, the app
  warns when a main clone has uncommitted changes while tasks exist. `tl info` names the
  workspace's `AGENTS.md` or `CLAUDE.md` (the user's notes on which repo does what), and the
  skill says to read it first.
- **Repos join a task on their own:** there's no Add repo button. The page re-reads the
  registry every 2 s, so `tl add-repo` shows up at once. Every 4 s (and before `tl info`,
  `list`, `status`, `check`) `adopt_worktrees` reads `git worktree list` in each clone and adds
  any worktree on a task's branch that the task doesn't list, e.g. one an agent made with
  `git worktree add`. An adopted repo has `createdBranch: false`, so Cancel never deletes its
  branch.
- **`tl guard`:** a Claude Code PreToolUse hook (README, "Keep agents in worktrees"). It reads
  the hook JSON, resolves the file's nearest existing folder (so a linked `.env.local` in a
  worktree isn't mistaken for the clone's), and when the file is in a workspace repo's main
  clone answers `deny` inside a task (`$TL_TASK` set) or `ask` outside one. Task folders,
  worktrees and the linked files pass. Any error means no answer: a broken guard never blocks.
- **Order:** the list shows tasks in the registry's array order (new ones are appended). Dragging
  a card calls `move_task`, which moves it before or after another one; there is no rank field,
  so the order lasts exactly as long as the task does.
- **Park:** `parked: true` on the task. Parking hangs up its terminals (the page asks first if
  a program is running) and nothing else; Resume clears the flag and opens a terminal in the
  start folder. Opening a terminal in a parked task resumes it. Parking stamps `parkedSince`;
  resuming adds the spell to `parkedMs`.
- **Time:** open time is now − `createdAt` − `parkedMs` − the current parked spell, computed
  when read (so it runs while the app is closed). Working time (`workMs`) is counted by the
  app's terminals: each chunk of output while a program other than the shell is in front adds
  the gap since the task's previous such chunk, capped at 1.5 s, so several terminals working at
  once count once. A terminal checks for that at most every 250 ms (the time in between is
  counted at the next check), so a program printing fast costs no extra syscalls or locks.
  Counts are written to the registry every 30 s, on park, on Done and Cancel, and on quit.
- **Summary:** `tl summary` stores up to 5 lines / 600 characters from the agent (the skill
  asks for it after each milestone); longer is refused (`TOO_LONG`) so the agent shortens it.
  It's the only thing an agent tells the app, and it goes through `tl` like everything else.
  Time and summary live on the task's registry entry, so Done and Cancel remove them with it.
- **Resume with agent:** `tl summary … --agent <name> --session <id>` stores only
  `{agent, session}` on the task, next to the summary; `--clear` drops both. The command comes
  from the user's template for that agent (`core/src/agents.rs`: built-ins for `claude`, `codex`
  and `kiro`, overridden or extended by `~/.tasklanes/agents.json`), with the session id
  substituted. Agents run `tl` without a prompt, so nothing they can store picks the program or
  its flags: the session id is `[A-Za-z0-9_-]`, starting alphanumeric, ≤ 128; templates are plain
  words with `{session}` exactly once; and there is deliberately no `tl` command that writes
  templates. The button opens a terminal in the task's start folder and types the command plus
  Enter; the Summary shows it as text first. `--resume "<command>"` (0.6) is accepted only when a
  template produces exactly that command, and 0.6 registries are migrated the same way on load:
  any other stored command is dropped, never run.
- **History:** as Done or Cancel forgets a task, it appends one JSON line to
  `~/.tasklanes/history.jsonl` (0600): id, title, description, summary, outcome (`done` /
  `cancelled`), branch, repos, `createdAt`, `endedAt`, `openMs`, `workMs`. It's built from the
  registry's copy at that moment, after the app saves the working time it hasn't written yet,
  so the last seconds count. A refused Done writes nothing. The file sits in the home, not the
  workspace's `.tasks` (which goes with its last task); one `write` per line on an append-only
  file keeps lines whole when `tl` and the app finish tasks at once, and a line that doesn't
  parse is skipped on read. Failing to write it never fails the Done or Cancel. It is local, like
  the rest: no telemetry. `tl history` and the History dialog read it; clearing deletes the file.

## Done

`done_check` reports everything Done would refuse over, changing nothing. `done` proceeds only
when there's nothing to report, or when the caller decided:

1. **Uncommitted or unpushed work in a repo:** refused unless forced. Forcing never loses work:
   uncommitted changes (including deletions, renames, symlinks, binaries and exec bits) are
   snapshotted to `refs/tasks/<id>/<repo>` through a throwaway index, and a branch with
   unpushed commits is kept. A branch is deleted only if the app created it and it is pushed or
   merged into base. "Pushed or merged" is judged after `git fetch origin <base>`, which Done always
   runs.
2. **Files outside git in a scratch folder:** the caller picks **archive** (moved under
   `~/.tasklanes/archive/<id>/`) or **delete** (never follows symlinks out of the folder).
3. Then the task's terminals are hung up, the worktrees are removed, and the task is forgotten.

## Cancel

`cancel` is the unsafe exit, behind one confirmation listing what will be lost: worktrees are
force-removed (or pruned if already gone), branches the app created are deleted with
`branch -D`, and a scratch folder is removed. Remote branches, branches that existed before the
task, folder tasks' folders and a task's `cwd` are never touched.

If creating a task fails partway (for example a branch is already checked out elsewhere), the
repos already set up are rolled back.

## Concurrency

The app and any number of `tl` processes share one registry. Every change takes a
cross-process lock, taken with an atomic `rename` and recording the owner's pid. A lock held by a
dead process is stolen safely; a live holder is waited for. Registry writes are atomic
(write + rename).

## Terminals

Each tab is a login shell (`$SHELL -l`) on a pty (`portable-pty`), started in the task's start
folder with `TL_TASK` set, the bundled `tl` first on `PATH`, and `TL_BIN` pointing at it (so a
`tl` launcher earlier on a login shell's PATH still runs the app's own binary). Output is batched
to the page (4 ms window, sent at once after a quiet spell) and drawn with xterm.js's WebGL
renderer. Only the shown tab holds a WebGL context; hidden tabs drop to xterm's DOM renderer,
which draws nothing while hidden, and get a fresh WebGL renderer when shown. macOS can restart
WebKit's GPU process under a live page: the canvases xterm rasterizes glyphs onto come back blank
with no event, and the renderer then uploads blank glyphs (backgrounds and the cursor still draw,
text doesn't, and a resize reuses the same atlas). So the page reads back one pixel of a canvas
like those every 3 s and, when it has gone, gives the shown tab a fresh renderer and glyph atlas.
A lost WebGL context is handled the same way instead of being restored in place; a tab whose
context keeps dying stays on the DOM renderer. The backend keeps 256 KB of scrollback
per terminal. A view attaches and receives the scrollback, then live output, in order. Status is
read without knowing the harness:

- **label:** the foreground process group's program (`claude`, `node`, `zsh`);
- **working:** output in the last 1.5 s;
- **needs input:** a bare BEL from the program (OSC title sequences, which also end in BEL,
  don't count).

The page colours them: red needs input, yellow working, green quiet (filled: a program in
front; ring: the bare shell), grey for exited, parked or no terminal.

Closing a tab hangs up both the shell's and the foreground job's process groups.

## Desktop app

Tauri 2 with the system webview; the release bundle is about 9 MB (17 MB universal). The page is
plain JavaScript with xterm.js and no build step. It calls a fixed set of Rust commands, which
are thin wrappers over `tl_core::service::Service`, the same code the tests drive. Terminal
output streams to the page over a Tauri channel per view.

Security: there's no server and no listening socket. The CSP is `script-src 'self'` and the
window has only `core:default` permissions, so the page can't touch the file system, run
commands or fetch URLs except through those commands. The page can open only a task's folder (or
the folder its terminals start in) in Finder; a bundle such as `X.app` is revealed, never
launched. A skill's path is typed at a prompt only after control characters are removed, so a
crafted file name can't press Enter.

## Testing

- `cargo test` drives the engine, the service and real ptys against throwaway git repos with
  bare origins: code tasks, plain and folder tasks, every Done rule, rollback, 10 tasks in
  threads, several `tl` processes at once, lock stealing, the CLI's JSON output and exit codes,
  and terminal behaviour (ordering, status, hang-up, 10 terminals at once, Unicode).
- `scripts/smoke-app.sh` runs the real app (debug build, `TL_SMOKE` set) against a throwaway
  `TL_HOME`. The page drives itself through every flow using the real backend.

## Not yet

Windows; terminals that survive quitting the app (tmux-style); code signing; a warning when
closing the window while terminals are running.
