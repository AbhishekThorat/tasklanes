# Contributing to Tasklanes

Tasklanes is open source (MIT) and contributions are welcome: bug reports, ideas, docs and code.

## Good ways to help

- **Use it and report what breaks.** Open an issue with what you did, what you expected, what
  happened, your macOS version, and the harness you were running (Claude Code, Codex, Kiro, ...).
- **Status detection for your harness.** Each terminal tab shows whether its program is working
  or waiting for you. If your agent CLI shows up wrong, an issue with a short recording helps.
- **Windows support.** The terminal layer already supports it; the engine has a few Unix-only
  parts. See the design notes.
- **Docs and the website** (`docs/`): unclear steps, typos, better examples.

For anything bigger than a small fix, please open an issue first so we can agree on the approach
before you spend time on it.

## Working on the code

You need the tools listed under "Build from source" in the README.

```bash
cargo test --locked -p tasklanes   # the core: 69 tests, about 30 seconds
scripts/smoke-app.sh               # the real app clicks through every flow (opens a window)
scripts/build-app.sh               # builds Tasklanes.app
```

- [docs/DESIGN.md](docs/DESIGN.md) explains tasks, worktrees, Done/Cancel and the terminals.
- Tests use throwaway folders and never touch your real repos or `~/.tasklanes`. Keep it that way:
  a test that needs a home folder should create one.
- Safety rules are the point of the tool: nothing may delete unpushed work or touch a user's main
  clone without saying so. Changes to Done, Cancel or worktree removal need a test that proves it.

## Dependencies

Fewer is better. A new crate or npm package needs a reason in the pull request. After changing
dependencies, run `python3 scripts/third-party-notices.py` to refresh `THIRD_PARTY_NOTICES.md`;
CI checks licences and advisories with `cargo deny` (`deny.toml`).

## Pull requests

- Keep each pull request to one change, with a clear description of what and why.
- `cargo test` and `cargo fmt --check` must pass.
- By contributing, you agree your work is released under the MIT licence of this project.

## Security issues

Please don't open public issues for vulnerabilities. See [SECURITY.md](SECURITY.md).
