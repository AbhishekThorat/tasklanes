# Security

## Reporting a problem

Please report security issues privately through GitHub: **Security → Report a vulnerability**
on this repository. Don't open a public issue for them. You'll get a reply within a week.

## What Tasklanes does and doesn't do

- The app opens no network ports and makes no network requests. It has no account, no server
  and no telemetry. Network access only happens when you (or a tool you run) do something like
  `git push` in one of its terminals.
- The window's page can only call the app's own commands (Tauri IPC) under a strict content
  security policy; it can't read files, run programs or load anything from the internet itself.
- Terminals are ordinary login shells running as you, with your permissions. Anything you run
  in them, including AI agents, can do whatever your user account can.
- Builds use locked dependency versions. CI checks Rust dependencies against the RustSec
  advisory database and an allow-list of licences and sources (`deny.toml`).
- Release builds are not yet code-signed or notarized. Check the `.sha256` file published with
  each release, or build from source.
