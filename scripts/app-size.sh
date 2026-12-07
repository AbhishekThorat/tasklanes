#!/usr/bin/env bash
# Reports the size of a built Tasklanes.app and of its zip, and fails if the zip is over budget.
#   scripts/app-size.sh <Tasklanes.app> [zip budget in KiB]
# Writes a Markdown table to $GITHUB_STEP_SUMMARY when run in GitHub Actions, and to stdout.
# The zip is made the way the release makes it (ditto), in a temp folder that is then removed.
set -euo pipefail
APP=${1:?usage: app-size.sh <Tasklanes.app> [zip budget KiB]}
BUDGET=${2:-}
test -x "$APP/Contents/MacOS/tasklanes" || { echo "not a built Tasklanes.app: $APP"; exit 1; }
TMP=$(mktemp -d); trap 'rm -rf "$TMP"' EXIT
ditto -c -k --keepParent "$APP" "$TMP/app.zip"
kib() { echo $(( ($1 + 1023) / 1024 )); }
mib() { awk -v b="$1" 'BEGIN { printf "%.1f MB", b / 1048576 }'; }
bytes() { stat -f%z "$1"; }
app=$(bytes "$APP/Contents/MacOS/tasklanes")
tl=$(bytes "$APP/Contents/MacOS/tl")
total=$(( $(du -sk "$APP" | cut -f1) * 1024 ))
zip=$(bytes "$TMP/app.zip")
archs=$(lipo -archs "$APP/Contents/MacOS/tasklanes")
table="| Tasklanes.app ($archs) | Size |
|---|---|
| Download (zip) | $(mib "$zip") |
| Installed | $(mib "$total") |
| ↳ app binary | $(mib "$app") |
| ↳ \`tl\` CLI | $(mib "$tl") |"
echo "$table"
[ -n "${GITHUB_STEP_SUMMARY:-}" ] && printf '%s\n\n' "$table" >> "$GITHUB_STEP_SUMMARY"
if [ -n "$BUDGET" ] && [ "$(kib "$zip")" -gt "$BUDGET" ]; then
  echo "::error::The zip is $(kib "$zip") KiB, over the budget of $BUDGET KiB. If the growth is worth it, raise the budget in the workflow."
  exit 1
fi
exit 0
