#!/bin/sh
# Builds Tessari Chat.app from the release binary (unsigned; sign when
# Developer ID credentials are present in the environment).
set -eu

ROOT="$(cd "$(dirname "$0")/../.." && pwd)"
VERSION=$(grep '^version = ' "$ROOT/Cargo.toml" | head -1 | cut -d'"' -f2)
APP="$ROOT/target/Tessari Chat.app"
BIN="$ROOT/target/release/tessari-chat-app"

test -x "$BIN" || { echo "release binary missing; run cargo build --release first" >&2; exit 1; }

# Freshness guard: refuse to ship a release binary older than the newest
# source file — a stale binary once reproduced a crash whose fix was
# already committed, because the rebuild step was skipped.
NEWEST_SRC="$(find "$ROOT/crates" -name '*.rs' -newer "$BIN" -print -quit 2>/dev/null || true)"
if [ -n "$NEWEST_SRC" ]; then
  echo "release binary is older than $NEWEST_SRC; run cargo build --release first" >&2
  exit 1
fi

rm -rf "$APP"
rm -rf "$ROOT/target/tessari-chat.app"
mkdir -p "$APP/Contents/MacOS" "$APP/Contents/Resources"
cp "$BIN" "$APP/Contents/MacOS/tessari-chat"
cp "$ROOT/docs/brand/logo.svg" "$APP/Contents/Resources/logo.svg"
cp "$ROOT/docs/brand/icon.icns" "$APP/Contents/Resources/icon.icns"

cat > "$APP/Contents/Info.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>CFBundleDevelopmentRegion</key><string>en</string>
  <key>CFBundleExecutable</key><string>tessari-chat</string>
  <key>CFBundleIdentifier</key><string>ai.tessari.macos.chat</string>
  <key>CFBundleInfoDictionaryVersion</key><string>6.0</string>
  <key>CFBundleName</key><string>Tessari Chat</string>
  <key>CFBundleDisplayName</key><string>Tessari Chat</string>
  <key>CFBundlePackageType</key><string>APPL</string>
  <key>CFBundleShortVersionString</key><string>$VERSION</string>
  <key>CFBundleVersion</key><string>$VERSION</string>
  <key>LSMinimumSystemVersion</key><string>14.0</string>
  <key>CFBundleIconFile</key><string>icon</string>
  <key>NSHighResolutionCapable</key><true/>
</dict>
</plist>
PLIST

# Ad-hoc sign so Gatekeeper treats it as a consistent bundle locally.
codesign --sign - --force "$APP" >/dev/null 2>&1 || true
echo "built: $APP (version $VERSION, ad-hoc signed)"
