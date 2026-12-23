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

# The layered icon for macOS 26 and later (light, dark, clear, tinted, with the
# system's glass); Jnana.icns above stays for older macOS. In CI a release never
# goes out without it; a local build without Xcode 26 keeps the .icns alone.
ICON_NAME=""
if script/macos-icon.sh compile dist/icon; then
  cp dist/icon/Assets.car "$APP/Contents/Resources/Assets.car"
  ICON_NAME="<key>CFBundleIconName</key><string>Jnana</string>"
elif [ -n "${CI:-}" ]; then
  exit 1
else
  echo "warning: bundling without the layered icon (Xcode 26 or newer needed)" >&2
fi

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
  ${ICON_NAME}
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
