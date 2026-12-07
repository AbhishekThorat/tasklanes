#!/usr/bin/env bash
# Builds "Tasklanes.app" (release) with the `tl` CLI bundled next to the app binary, so every
# terminal the app opens has `tl` on PATH.
#   scripts/build-app.sh             this Mac's architecture → target/release/bundle/macos/
#   scripts/build-app.sh universal   Intel + Apple Silicon   → target/universal-apple-darwin/release/bundle/macos/
#                                    (needs: rustup target add aarch64-apple-darwin x86_64-apple-darwin)
set -euo pipefail
ROOT=$(cd "$(dirname "$0")/.." && pwd)
cd "$ROOT"
mkdir -p desktop/binaries
if [ "${1:-}" = "universal" ]; then
  for t in x86_64-apple-darwin aarch64-apple-darwin; do
    cargo build --locked --release -p tasklanes --target "$t"
    command cp -f "target/$t/release/tl" "desktop/binaries/tl-$t"   # Tauri builds each arch first
  done
  lipo -create -output desktop/binaries/tl-universal-apple-darwin \
    target/x86_64-apple-darwin/release/tl target/aarch64-apple-darwin/release/tl
  TARGET=(--target universal-apple-darwin); OUT="$ROOT/target/universal-apple-darwin/release/bundle/macos"
else
  TRIPLE=$(rustc -vV | sed -n 's/^host: //p')
  cargo build --locked --release -p tasklanes
  command cp -f target/release/tl "desktop/binaries/tl-$TRIPLE"
  TARGET=(); OUT="$ROOT/target/release/bundle/macos"
fi
cd desktop
[ -d node_modules ] || npm ci --no-fund --no-audit
npx tauri build ${TARGET[@]+"${TARGET[@]}"} --config '{"bundle":{"externalBin":["binaries/tl"]}}' -- --locked
APP="$OUT/Tasklanes.app"
test -x "$APP/Contents/MacOS/tl" && test -x "$APP/Contents/MacOS/tasklanes"
du -sh "$APP"
echo "built: $APP"
