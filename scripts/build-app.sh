#!/usr/bin/env bash
# Builds "Task Switcher.app" (release) with the `ts` CLI bundled next to the app binary, so every
# terminal the app opens has `ts` on PATH.
#   scripts/build-app.sh             this Mac's architecture → target/release/bundle/macos/
#   scripts/build-app.sh universal   Intel + Apple Silicon   → target/universal-apple-darwin/release/bundle/macos/
#                                    (needs: rustup target add aarch64-apple-darwin x86_64-apple-darwin)
set -euo pipefail
ROOT=$(cd "$(dirname "$0")/.." && pwd)
cd "$ROOT"
mkdir -p desktop/binaries
if [ "${1:-}" = "universal" ]; then
  for t in x86_64-apple-darwin aarch64-apple-darwin; do
    cargo build --locked --release -p task-switcher --target "$t"
    command cp -f "target/$t/release/ts" "desktop/binaries/ts-$t"   # Tauri builds each arch first
  done
  lipo -create -output desktop/binaries/ts-universal-apple-darwin \
    target/x86_64-apple-darwin/release/ts target/aarch64-apple-darwin/release/ts
  TARGET=(--target universal-apple-darwin); OUT="$ROOT/target/universal-apple-darwin/release/bundle/macos"
else
  TRIPLE=$(rustc -vV | sed -n 's/^host: //p')
  cargo build --locked --release -p task-switcher
  command cp -f target/release/ts "desktop/binaries/ts-$TRIPLE"
  TARGET=(); OUT="$ROOT/target/release/bundle/macos"
fi
cd desktop
[ -d node_modules ] || npm ci --no-fund --no-audit
npx tauri build ${TARGET[@]+"${TARGET[@]}"} --config '{"bundle":{"externalBin":["binaries/ts"]}}' -- --locked
APP="$OUT/Task Switcher.app"
test -x "$APP/Contents/MacOS/ts" && test -x "$APP/Contents/MacOS/task-switcher"
du -sh "$APP"
echo "built: $APP"
