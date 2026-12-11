#!/bin/sh
# Build WifiQR.app. Usage: scripts/bundle.sh [--install]
#   SIGN_IDENTITY  codesign identity (default "-" = ad-hoc).
#                  Use a stable identity, so macOS keeps the camera permission
#                  after a rebuild.
set -eu
cd "$(dirname "$0")/.."

cargo build --release
TARGET_DIR="${CARGO_TARGET_DIR:-$(cargo metadata --format-version 1 --no-deps \
  | sed -E 's/.*"target_directory":"([^"]+)".*/\1/')}"

APP=build/WifiQR.app
rm -rf "$APP"
mkdir -p "$APP/Contents/MacOS"
cp "$TARGET_DIR/release/wifiqr" "$APP/Contents/MacOS/wifiqr"
cp Info.plist "$APP/Contents/Info.plist"
codesign --force --sign "${SIGN_IDENTITY:--}" --identifier com.fry.wifiqr "$APP"
echo "built $APP"

if [ "${1:-}" = "--install" ]; then
  mkdir -p "$HOME/Applications" "$HOME/.local/bin"
  rm -rf "$HOME/Applications/WifiQR.app"
  cp -R "$APP" "$HOME/Applications/WifiQR.app"
  install -m 755 scripts/wifiqr-shim.sh "$HOME/.local/bin/wifiqr"
  echo "installed ~/Applications/WifiQR.app and ~/.local/bin/wifiqr"
fi
