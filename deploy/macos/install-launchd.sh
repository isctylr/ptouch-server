#!/usr/bin/env bash
set -euo pipefail

REPO_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
INSTALL_DIR="${PTOUCH_INSTALL_DIR:-$HOME/Library/Application Support/ptouch-server/app}"
DATA_DIR="${PTOUCH_DATA_DIR:-$HOME/Library/Application Support/ptouch-server}"
LOG_DIR="${PTOUCH_LOG_DIR:-$HOME/Library/Logs/ptouch-server}"
PLIST_PATH="$HOME/Library/LaunchAgents/com.ptouch-server.plist"
BIND="${PTOUCH_BIND:-[::]:8631}"
PTOUCH_BIN="${PTOUCH_BIN:-$(command -v ptouch || echo /opt/homebrew/bin/ptouch)}"

if [ ! -x "$PTOUCH_BIN" ]; then
  echo "Error: ptouch CLI not found or not executable at: $PTOUCH_BIN" >&2
  exit 1
fi

if [ ! -f "$REPO_DIR/vendor/labeler/public/index.html" ]; then
  echo "Error: vendor/labeler submodule is not initialized. Run: git submodule update --init --recursive" >&2
  exit 1
fi

echo "Building ptouch-server release binary..."
(cd "$REPO_DIR" && cargo build --release)

mkdir -p "$INSTALL_DIR" "$DATA_DIR" "$LOG_DIR" "$HOME/Library/LaunchAgents"
cp "$REPO_DIR/target/release/ptouch-server" "$INSTALL_DIR/ptouch-server"
chmod +x "$INSTALL_DIR/ptouch-server"

rm -rf "$INSTALL_DIR/web" "$INSTALL_DIR/addon" "$INSTALL_DIR/fonts"
cp -R "$REPO_DIR/vendor/labeler/public" "$INSTALL_DIR/web"
cp -R "$REPO_DIR/addon" "$INSTALL_DIR/addon"
cp -R "$REPO_DIR/vendor/labeler/fonts" "$INSTALL_DIR/fonts"

sed \
  -e "s|__INSTALL_DIR__|$INSTALL_DIR|g" \
  -e "s|__DATA_DIR__|$DATA_DIR|g" \
  -e "s|__LOG_DIR__|$LOG_DIR|g" \
  -e "s|__BIND__|$BIND|g" \
  -e "s|__PTOUCH_BIN__|$PTOUCH_BIN|g" \
  "$REPO_DIR/deploy/macos/com.ptouch-server.plist.template" > "$PLIST_PATH"

if [ -n "${PTOUCH_API_TOKEN:-}" ]; then
  /usr/libexec/PlistBuddy -c "Add :EnvironmentVariables:PTOUCH_API_TOKEN string $PTOUCH_API_TOKEN" "$PLIST_PATH"
fi
if [ -n "${PTOUCH_PUBLIC_URL:-}" ]; then
  /usr/libexec/PlistBuddy -c "Add :EnvironmentVariables:PTOUCH_PUBLIC_URL string $PTOUCH_PUBLIC_URL" "$PLIST_PATH"
fi

plutil -lint "$PLIST_PATH"

UID_NUM="$(id -u)"
launchctl bootout "gui/$UID_NUM" "$PLIST_PATH" 2>/dev/null || true
launchctl bootstrap "gui/$UID_NUM" "$PLIST_PATH"

echo "Installed and started com.ptouch-server"
echo "Web UI: http://127.0.0.1:${BIND##*:}/"
echo "MCP:    http://127.0.0.1:${BIND##*:}/mcp"
echo "Logs:   $LOG_DIR/ptouch-server.out.log"
