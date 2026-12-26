#!/bin/sh
# Builds the local installable DMG for Tessari Chat.app with an Applications link.
# The bundle is ad-hoc signed (not notarized): open via right-click Open on first launch.
set -eu

ROOT="$(cd "$(dirname "$0")/../.." && pwd)"
VERSION=$(grep '^version = ' "$ROOT/Cargo.toml" | head -1 | cut -d'"' -f2)
APP="$ROOT/target/Tessari Chat.app"
DMG="$ROOT/target/Tessari-Chat-${VERSION}.dmg"
STAGE="$ROOT/target/dmg-staging"

if [ ! -d "$APP" ]; then
  sh "$ROOT/deploy/macos/build-app-bundle.sh"
fi

codesign --verify --deep --strict "$APP"

cleanup() {
  rm -rf "$STAGE"
}
trap cleanup EXIT

cleanup
mkdir -p "$STAGE"
cp -R "$APP" "$STAGE/Tessari Chat.app"
ln -s /Applications "$STAGE/Applications"

rm -f "$DMG"
hdiutil create -volname "Tessari Chat" -srcfolder "$STAGE" -ov -format UDZO "$DMG"
echo "built: $DMG (version $VERSION, local ad-hoc signed, not notarized)"
