#!/usr/bin/env bash
set -euo pipefail

PLIST_PATH="$HOME/Library/LaunchAgents/com.ptouch-mac.server.plist"
UID_NUM="$(id -u)"

if [ -f "$PLIST_PATH" ]; then
  launchctl bootout "gui/$UID_NUM" "$PLIST_PATH" 2>/dev/null || true
  rm -f "$PLIST_PATH"
  echo "Stopped and removed $PLIST_PATH"
else
  echo "LaunchAgent not installed at $PLIST_PATH"
fi
