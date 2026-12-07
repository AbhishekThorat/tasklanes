#!/usr/bin/env bash
# End-to-end smoke test of the real desktop app (debug build): a throwaway workspace with two
# repos, then the page drives itself through every flow (desktop/ui/smoke.js) against the real
# Rust backend, terminals and git. Prints each step; exits non-zero on failure.
# A window opens for ~30 s while it runs. HOME and TL_HOME point into a temp folder, so your
# own state is never touched.
set -euo pipefail
ROOT=$(cd "$(dirname "$0")/.." && pwd)
cargo build -q --manifest-path "$ROOT/Cargo.toml" -p tasklanes -p tasklanes-desktop
T=$(cd "$(mktemp -d /tmp/ts-smoke.XXXXXX)" && pwd -P)   # /tmp is a symlink; the app stores real paths
APP=
trap '[ -n "$APP" ] && kill $APP 2>/dev/null; rm -rf "$T"' EXIT
# HOME too, so nothing (not even a stale binary that ignores TL_HOME) can reach your real state.
mkdir -p "$T/user"; export HOME="$T/user"
export GIT_CONFIG_GLOBAL=/dev/null GIT_CONFIG_NOSYSTEM=1 GIT_AUTHOR_NAME=smoke GIT_AUTHOR_EMAIL=smoke@example.invalid \
       GIT_COMMITTER_NAME=smoke GIT_COMMITTER_EMAIL=smoke@example.invalid TL_HOME="$T/home"
for r in web api; do
  git init -q --bare -b main "$T/origins/$r.git"
  git init -q -b main "$T/ws/$r"
  printf '# %s\n' "$r" > "$T/ws/$r/README.md"; printf 'node_modules/\n.env.local\n' > "$T/ws/$r/.gitignore"
  git -C "$T/ws/$r" add -A; git -C "$T/ws/$r" commit -qm init
  git -C "$T/ws/$r" remote add origin "$T/origins/$r.git"; git -C "$T/ws/$r" push -q -u origin main
done
"$ROOT/target/debug/tl" init "$T/ws" >/dev/null
test -f "$T/home/registry.json" || { echo "FAIL: the throwaway workspace wasn't registered"; exit 1; }
mkdir -p "$T/mine" && echo keep > "$T/mine/keep.md"
TL_SMOKE="$T/mine" "$ROOT/target/debug/tasklanes" > "$T/log" 2>&1 & APP=$!
for _ in $(seq 1 240); do grep -qE "smoke: (PASS|FAIL)" "$T/log" && break; sleep 0.5; done
grep "^\[page\]" "$T/log" | sed 's/^\[page\] //' || true
[ "$(cat "$T/mine/keep.md")" = keep ] || { echo "FAIL: the folder task's file changed"; exit 1; }
grep -q "smoke: PASS" "$T/log"
