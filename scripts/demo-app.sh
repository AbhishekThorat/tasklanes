#!/usr/bin/env bash
# Records the demo video of the real app: a release build plays ui/demo.js against a made-up
# workspace (two repos, a stand-in agent and dev server), and scripts/record-window.swift films
# just its window.
#   scripts/demo-app.sh [out.mp4]      default: target/tasklanes-demo.mp4
#   scripts/demo-app.sh --no-record    play the demo without filming it
# Everything lives in /Users/Shared/tasklanes-demo (a path without your user name, as it shows
# in the video) and is removed afterwards. HOME points there too, so your own state, shell
# config and git config are never read or touched. Recording needs Screen Recording permission
# for the terminal app that runs this script (System Settings → Privacy & Security).
set -euo pipefail
ROOT=$(cd "$(dirname "$0")/.." && pwd)
OUT=${1:-$ROOT/target/tasklanes-demo.mp4}
RECORD=1; [ "${1:-}" = "--no-record" ] && RECORD=0
D=/Users/Shared/tasklanes-demo
[ -e "$D" ] && { echo "$D exists (a demo still running?). Remove it first."; exit 1; }

echo "building the app with the demo enabled…"
cargo build -q --locked --release --manifest-path "$ROOT/Cargo.toml" -p tasklanes
cargo build -q --locked --release --manifest-path "$ROOT/Cargo.toml" -p tasklanes-desktop --features demo,tauri/custom-protocol
REC=$ROOT/target/record-window
if [ $RECORD = 1 ]; then
  [ "$REC" -nt "$ROOT/scripts/record-window.swift" ] || swiftc -O "$ROOT/scripts/record-window.swift" -o "$REC" 2>/dev/null
  "$REC" --check
fi

APP= RECPID=
cleanup() {
  set +e   # a killed process's status must not stop the cleanup half-way
  [ -n "$RECPID" ] && { kill -INT "$RECPID"; wait "$RECPID"; } 2>/dev/null
  [ -n "$APP" ] && { kill "$APP"; wait "$APP"; } 2>/dev/null
  rm -rf "$D"
}
trap cleanup EXIT
mkdir -p "$D/bin" "$D/libexec" "$D/.origins"
export HOME=$D TL_HOME=$D/.tasklanes SHELL=/bin/zsh
export GIT_CONFIG_GLOBAL=$D/.gitconfig GIT_CONFIG_NOSYSTEM=1
printf '[user]\n\tname = Demo\n\temail = demo@example.invalid\n[init]\n\tdefaultBranch = main\n[advice]\n\tdetachedHead = false\n' > "$GIT_CONFIG_GLOBAL"
unset TERM_PROGRAM TERM_SESSION_ID
# A plain prompt: the folder name and %, nothing about this machine.
cat > "$D/.zshrc" <<EOF
export PATH="$D/bin:\$PATH"
PROMPT='%F{244}%1~%f %# '
PROMPT_EOL_MARK=''
unset HISTFILE
unsetopt PROMPT_SP
EOF
touch "$D/.zshenv" "$D/.zprofile"

# The stand-ins. Each runs under its own copy of bash, so the tab shows "agent" or "dev" (a tab
# is labelled by the foreground program's executable).
for n in agent dev; do cp /bin/bash "$D/libexec/$n"; codesign -f -s - "$D/libexec/$n" 2>/dev/null; done
cp "$ROOT/scripts/demo/agent" "$D/bin/agent"; cp "$ROOT/scripts/demo/dev" "$D/bin/dev"
sed -i '' "1s|.*|#!$D/libexec/agent|" "$D/bin/agent"; sed -i '' "1s|.*|#!$D/libexec/dev|" "$D/bin/dev"
chmod +x "$D/bin/"*

# The workspace (demo.js chooses it): two small repos, pushed to local "origins".
for r in web api; do
  git init -q --bare "$D/.origins/$r.git"
  mkdir -p "$D/code/$r"
  cp -R "$ROOT/scripts/demo/$r/." "$D/code/$r/"
  git -C "$D/code/$r" init -q
  git -C "$D/code/$r" add -A; git -C "$D/code/$r" commit -qm "Initial commit"
  git -C "$D/code/$r" remote add origin "$D/.origins/$r.git"; git -C "$D/code/$r" push -q -u origin main
  git -C "$D/code/$r" remote set-head origin main
done
# No workspace yet: choosing it is the demo's first step (ui/demo.js knows this path).

LOG=$D/.app.log
TL_SMOKE=demo "$ROOT/target/release/tasklanes" > "$LOG" 2>&1 & APP=$!
for _ in $(seq 1 120); do grep -q "demo: ready" "$LOG" && break; sleep 0.25; done
grep -q "demo: ready" "$LOG" || { cat "$LOG"; echo "the demo didn't start"; exit 1; }
if [ $RECORD = 1 ]; then "$REC" "$APP" "$OUT" 30 2 & RECPID=$!; fi
for _ in $(seq 1 600); do grep -qE "demo: (end|FAIL)" "$LOG" && break; sleep 0.25; done
grep "^\[page\] demo:" "$LOG" | sed 's/^\[page\] //'
if [ $RECORD = 1 ]; then kill -INT "$RECPID"; wait "$RECPID"; RECPID=; fi
grep -q "demo: end" "$LOG"
