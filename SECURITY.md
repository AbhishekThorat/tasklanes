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
- Releases are built only by this repository's release workflow, from a tagged commit that is
  already on `main`, after the maintainer approves the run. Each zip has a signed build-provenance
  attestation: `gh attestation verify Tasklanes-mac-universal.zip -R AbhishekThorat/tasklanes`
  shows the workflow and commit it came from, and fails if the file was changed.
- Release builds are not yet code-signed or notarized by Apple. Check the attestation or the
  `.sha256` file published with each release, or build from source (see the README).

## Forks and pull requests

- A fork is its own copy; nothing done in a fork changes this repository or its releases.
- Pull requests from forks run CI with a read-only token and no access to secrets. No workflow
  uses `pull_request_target`, and the release workflow only runs in this repository.
- Every change to `main` is reviewed by the maintainer (`.github/CODEOWNERS`), and release tags
  can only be created by the maintainer.
