#!/bin/sh
# Command-line entry for WifiQR.app.
# The camera window starts through `open`, so macOS gives the camera
# permission to WifiQR.app and not to the terminal.
APP="$HOME/Applications/WifiQR.app"
for a in "$@"; do
  case "$a" in
    -c|--clipboard|-f|--file|-p|--payload|-h|--help)
      exec "$APP/Contents/MacOS/wifiqr" "$@" ;;
  esac
done
exec open -n "$APP" --args "$@"
