#!/usr/bin/env bash
# Package a release build of Jnana as a macOS .app and zip it.
#   script/bundle-macos.sh <target-triple> <version>
# e.g. script/bundle-macos.sh aarch64-apple-darwin 0.1.0-alpha.1
# PROFILE=release-local bundles a local build of that profile (default release).
# Output: dist/Jnana-<version>-macos-<arch>.zip
set -euo pipefail
cd "$(dirname "$0")/.."

TARGET=${1:?target triple}
VERSION=${2:?version}
ARCH=${TARGET%%-*}
[ "$ARCH" = "aarch64" ] && ARCH=arm64
BIN="target/$TARGET/${PROFILE:-release}/jnana"
APP="dist/Jnana.app"

rm -rf dist && mkdir -p "$APP/Contents/MacOS" "$APP/Contents/Resources"
cp "$BIN" "$APP/Contents/MacOS/Jnana"
cp brand/icons/macos/Jnana.icns "$APP/Contents/Resources/Jnana.icns"

cat > "$APP/Contents/Info.plist" <<EOF
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>CFBundleName</key><string>Jnana</string>
  <key>CFBundleDisplayName</key><string>Jnana</string>
  <key>CFBundleIdentifier</key><string>dev.jnana.app</string>
  <key>CFBundleExecutable</key><string>Jnana</string>
  <key>CFBundleIconFile</key><string>Jnana</string>
  <key>CFBundlePackageType</key><string>APPL</string>
  <key>CFBundleShortVersionString</key><string>${VERSION%%-*}</string>
  <key>CFBundleVersion</key><string>${VERSION}</string>
  <key>LSMinimumSystemVersion</key><string>11.0</string>
  <key>LSApplicationCategoryType</key><string>public.app-category.developer-tools</string>
  <key>NSHighResolutionCapable</key><true/>
  <key>NSSupportsAutomaticGraphicsSwitching</key><true/>
</dict>
</plist>
EOF

# A signature is required for arm64 binaries to launch. None of these is a
# Developer ID signature, so Gatekeeper still warns on first open (see README).
# - JNANA_SIGN_IDENTITY names a code-signing identity to use.
# - Else a local self-signed "Jnana Local Dev" certificate is used when the
#   keychain has one: every build then has the same identity, so the macOS
#   keychain's Always Allow for saved passwords holds across builds.
# - Else ad hoc (CI): each build is a new identity to the keychain.
SIGN_ID=${JNANA_SIGN_IDENTITY:-}
if [ -z "$SIGN_ID" ] && security find-identity -p codesigning 2>/dev/null | grep -q '"Jnana Local Dev"'; then
  SIGN_ID="Jnana Local Dev"
fi
codesign --force --deep --sign "${SIGN_ID:--}" "$APP"
echo "Signed with: ${SIGN_ID:-ad hoc}"

ZIP="dist/Jnana-${VERSION}-macos-${ARCH}.zip"
ditto -c -k --keepParent "$APP" "$ZIP"
shasum -a 256 "$ZIP" | tee "$ZIP.sha256"
