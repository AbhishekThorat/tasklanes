# Tasklanes: agent guide

Tasklanes is a macOS app (Tauri 2) for running many tasks in parallel, each with its own git
worktrees and terminals, plus the `tl` CLI. `README.md` covers use and building;
`docs/DESIGN.md` covers how it works and why. Read the relevant part before changing behaviour.

## Layout

- `core/src/engine.rs`: tasks, worktrees, status, patches, Done/Cancel safety rules, the
  cross-process registry lock. `service.rs`: everything the app does, as plain Rust calls.
  `term.rs`: terminals (a login shell per tab on a pty). `main.rs`: the `tl` CLI.
- `core/skills/tasklanes/SKILL.md`: the built-in skill, compiled into the binary.
- `desktop/src/main.rs`: Tauri commands, thin wrappers over `Service`.
- `desktop/ui/`: the page. Plain JS, no build step, no framework, no outside hosts (CSP).
  `smoke.js` and `demo.js` drive the real page; keep them working when the UI changes.
- `docs/`: the website (GitHub Pages). `site.js` is a simulated copy of the app for the live
  demo: when the app's UI or flow changes, change the demo to match.

## Commands

```bash
cargo test                       # all scenario tests; temp folders only
cargo clippy --all-targets
cargo fmt --all
scripts/build-app.sh             # release app → target/release/bundle/macos/
scripts/smoke-app.sh             # the real app clicks through every flow (opens a window)
```

## Rules

- **Never lose work.** Done refuses while anything is uncommitted or unpushed; forcing saves it
  in git first. Cancel deletes only what the task made. Any change near these paths needs a
  scenario test in `core/tests/`.
- Everything from git, Rust or the user reaches HTML through `esc()` or `textContent`.
- The webview is macOS 13's WebKit: no `light-dark()`, `color-mix()`, or grid layout on
  `<button>` elements (it sizes them as one line).
- `tl` and the app never start an agent themselves, and don't talk to one: the skill and
  `tl info` are the only bridge.
- A behaviour change updates `README.md`, `docs/DESIGN.md`, the skill, and the website when
  they describe it.
- Releases: bump `version` in `desktop/tauri.conf.json` and both `Cargo.toml` files.
