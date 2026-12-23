#!/usr/bin/env bash
# Compile the layered app icon (brand/icons/macos/Jnana.icon, macOS 26 and later)
# into an asset catalog with Apple's actool. Needs a full Xcode 26 or newer.
#   script/macos-icon.sh check               is this Xcode new enough?
#   script/macos-icon.sh compile <out-dir>   writes <out-dir>/Assets.car
set -euo pipefail
cd "$(dirname "$0")/.."

check() {
  local version
  version=$(xcodebuild -version 2>/dev/null | awk 'NR==1 {print $2}') || version=""
  if [ -z "$version" ] || [ "${version%%.*}" -lt 26 ]; then
    echo "::error::The app icon needs Xcode 26 or newer to compile; found '${version:-none}' ($(xcode-select -p 2>/dev/null || echo 'no developer directory'))." >&2
    return 1
  fi
  xcrun --find actool >/dev/null || { echo "::error::actool not found in Xcode $version." >&2; return 1; }
  echo "Xcode $version"
}

compile() {
  local out=$1 log
  check
  mkdir -p "$out"
  log="$out/actool.log"
  # Target 26.0: the catalog is for the layered icon; older macOS has Jnana.icns.
  xcrun actool brand/icons/macos/Jnana.icon \
    --compile "$out" \
    --app-icon Jnana \
    --platform macosx \
    --target-device mac \
    --minimum-deployment-target 26.0 \
    --output-partial-info-plist "$out/partial.plist" \
    --output-format human-readable-text --notices --warnings --errors 2>&1 | tee "$log"
  # actool can exit 0 having written nothing usable, so look at what it made.
  if [ ! -s "$out/Assets.car" ] || ! grep -q '<key>CFBundleIconName</key>' "$out/partial.plist"; then
    echo "::error::actool did not compile the app icon (see the output above)." >&2
    return 1
  fi
}

case "${1:-}" in
  check) check ;;
  compile) compile "${2:?output directory}" ;;
  *) echo "usage: script/macos-icon.sh check | compile <out-dir>" >&2; exit 2 ;;
esac
