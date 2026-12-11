#!/usr/bin/env bash
# Install (or update) Jnana.app on macOS without the Gatekeeper prompt.
#
#   curl -fsSL https://raw.githubusercontent.com/ravikirankalal/Jnana/main/script/install-macos.sh | bash
#   script/install-macos.sh [--version 0.1.0-alpha.7] [--dest DIR] [--open]
#
# Default: downloads the release zip with curl, checks its SHA-256 against the
# published checksum, and copies Jnana.app into /Applications. macOS marks a
# file as quarantined only when the app that downloaded it asks for that
# (browsers, Mail, AirDrop do; curl does not), so the installed app opens
# without the "cannot be opened" prompt. Nothing is removed or bypassed: the
# quarantine flag is simply never set. You are trusting this repository's
# releases and their published checksums.
#
# Releases are not signed with an Apple Developer ID, so macOS treats each
# version as a new app: the first time an update reads a saved password, the
# Keychain asks once; choose "Always Allow".
set -euo pipefail

REPO="ravikirankalal/Jnana"
DEST="/Applications"
VERSION=""
OPEN=0

die() { echo "install-macos: $*" >&2; exit 1; }
say() { echo "==> $*"; }

while [ $# -gt 0 ]; do
  case "$1" in
    --version) VERSION="${2:?--version needs a value}"; VERSION="${VERSION#v}"; shift 2 ;;
    --dest) DEST="${2:?--dest needs a directory}"; shift 2 ;;
    --open) OPEN=1; shift ;;
    -h|--help) sed -n '2,18p' "$0" 2>/dev/null | sed 's/^# \{0,1\}//'; exit 0 ;;
    *) die "unknown option: $1 (try --help)" ;;
  esac
done

[ "$(uname -s)" = "Darwin" ] || die "this installs the macOS app; on other systems build with 'cargo run --release'"

case "$(uname -m)" in
  arm64) ARCH=arm64 ;;
  x86_64) ARCH=x86_64 ;;
  *) die "unsupported CPU: $(uname -m)" ;;
esac

if [ ! -d "$DEST" ] || [ ! -w "$DEST" ]; then
  [ "$DEST" = "/Applications" ] || die "$DEST is not a writable directory"
  DEST="$HOME/Applications"
  mkdir -p "$DEST"
  say "/Applications is not writable by $(id -un); installing into $DEST"
fi

WORK=$(mktemp -d "${TMPDIR:-/tmp}/jnana-install.XXXXXX")
trap 'rm -rf "$WORK"' EXIT

[ "$ARCH" = arm64 ] || die "release builds are Apple Silicon only for now"
{
  if [ -z "$VERSION" ]; then
    # Newest release, pre-releases included (/releases/latest skips those).
    TAG=$(curl -fsSL "https://api.github.com/repos/$REPO/releases?per_page=1" \
      | sed -n 's/^ *"tag_name": *"\([^"]*\)".*/\1/p' | head -n1)
    [ -n "$TAG" ] || die "could not find the latest release of $REPO"
    VERSION="${TAG#v}"
  fi
  ZIP="Jnana-$VERSION-macos-$ARCH.zip"
  URL="https://github.com/$REPO/releases/download/v$VERSION/$ZIP"
  say "Downloading Jnana $VERSION"
  curl -fL --progress-bar -o "$WORK/$ZIP" "$URL" || die "download failed: $URL"
  curl -fsSL -o "$WORK/$ZIP.sha256" "$URL.sha256" || die "checksum download failed: $URL.sha256"
  want=$(awk '{print $1; exit}' "$WORK/$ZIP.sha256")
  got=$(shasum -a 256 "$WORK/$ZIP" | awk '{print $1}')
  [ -n "$want" ] && [ "$want" = "$got" ] || die "checksum mismatch for $ZIP (expected $want, got $got); not installing"
  say "Checksum OK ($got)"
  ditto -x -k "$WORK/$ZIP" "$WORK"
}

[ -d "$WORK/Jnana.app" ] || die "no Jnana.app in the downloaded zip"
codesign --verify --deep "$WORK/Jnana.app" || die "Jnana.app failed its code-signature check; not installing"

# Only the app itself has to quit. An agent's relay (`Jnana --mcp`) is a
# command-line process its client starts: it keeps running from the old copy
# and uses the new one the next time its client starts it. (`--automation-mcp`
# is a debug-build flag; a release build given it opens the app, so it counts
# as the app.) The executable's own path is cut off first, so a bundle in a
# folder whose name contains " --mcp " still counts as the app.
app_running() {
  local pid exe args
  for pid in $(pgrep -x Jnana || true); do
    exe=$(ps -ww -o comm= -p "$pid" 2>/dev/null) || continue
    args=$(ps -ww -o args= -p "$pid" 2>/dev/null) || continue
    case "$args" in
      "$exe"*) args=${args#"$exe"} ;;
      *) return 0 ;;
    esac
    # ps can show the environment after the arguments, as `\012NAME=value`.
    args=${args%%\\012*}
    case " $args " in
      *" --mcp "*) ;;
      *) return 0 ;;
    esac
  done
  return 1
}

if app_running; then
  say "Quitting the running Jnana"
  osascript -e 'tell application "Jnana" to quit' >/dev/null 2>&1 || true
  for _ in 1 2 3 4 5 6 7 8 9 10; do app_running || break; sleep 1; done
  ! app_running || die "Jnana is still running; quit it and run this again"
fi
if pgrep -xq Jnana; then
  say "Leaving running agent relays alone; they use the new version when their client restarts them"
fi

rm -rf "$DEST/Jnana.app"
ditto "$WORK/Jnana.app" "$DEST/Jnana.app"

if xattr -p com.apple.quarantine "$DEST/Jnana.app" >/dev/null 2>&1; then
  echo "install-macos: note: $DEST/Jnana.app is quarantined (it came from a quarantined download), so macOS will ask before the first launch." >&2
fi

say "Installed Jnana $VERSION in $DEST/Jnana.app"
if [ "$OPEN" = 1 ]; then open "$DEST/Jnana.app"; else echo "    Open it from Launchpad or run: open -a Jnana"; fi
