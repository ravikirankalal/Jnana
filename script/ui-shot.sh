#!/usr/bin/env bash
# Drive the running Jnana window for verification screenshots, waiting on
# conditions instead of fixed sleeps.
#
#   script/ui-shot.sh start <display> <config-dir> [scale]   start Xvfb if needed and the app; returns when its window exists
#   script/ui-shot.sh settle <display>                        return once two consecutive frames are identical (max ~5 s)
#   script/ui-shot.sh click <display> <x> <y> [button]        click, then settle
#   script/ui-shot.sh key <display> <keys...>                 xdotool key, then settle
#   script/ui-shot.sh type <display> <text>                   type text, then settle
#   script/ui-shot.sh shot <display> <file.png>               settle, then capture the screen
#   script/ui-shot.sh stop <display>                          stop the app started on that display
#
# Coordinates are screen pixels (at scale 2, logical × 2).
set -euo pipefail
cd "$(dirname "$0")/.."

cmd=${1:?command}; disp=${2:?display}; shift 2
export DISPLAY=$disp

frame() { import -window root -depth 8 rgb:- 2>/dev/null | md5sum | cut -d' ' -f1; }

settle() {
  local prev cur
  prev=$(frame)
  for _ in $(seq 1 50); do
    sleep 0.1
    cur=$(frame)
    [ "$cur" = "$prev" ] && return 0
    prev=$cur
  done
}

case "$cmd" in
  start)
    cfg=${1:?config dir}; scale=${2:-1}
    if ! xdpyinfo >/dev/null 2>&1; then
      w=$((1600 * scale)); h=$((1000 * scale))
      setsid Xvfb "$disp" -screen 0 "${w}x${h}x24" >/dev/null 2>&1 < /dev/null &
      for _ in $(seq 1 50); do xdpyinfo >/dev/null 2>&1 && break; sleep 0.1; done
    fi
    GPUI_X11_SCALE_FACTOR=$scale JNANA_NO_KEYCHAIN=1 JNANA_CONFIG_DIR=$cfg \
      setsid target/debug/jnana >"$cfg/app-${disp#:}.log" 2>&1 < /dev/null &
    # Without a window manager the window has no name or class; it is the one
    # top-level window larger than 1x1. Wait for it (max ~20 s), then settle.
    for _ in $(seq 1 200); do
      xwininfo -root -children 2>/dev/null | grep -qE '[0-9]{3,}x[0-9]{3,}\+' && break
      sleep 0.1
    done
    settle
    ;;
  settle) settle ;;
  click) xdotool mousemove "$1" "$2" click "${3:-1}"; settle ;;
  key) xdotool key "$@"; settle ;;
  type) xdotool type --delay 5 "$*"; settle ;;
  shot) settle; import -window root "${1:?file}" ;;
  stop)
    for p in $(pgrep -f target/debug/jnana || true); do
      tr '\0' '\n' </proc/"$p"/environ 2>/dev/null | grep -qx "DISPLAY=$disp" && kill "$p"
    done
    ;;
  *) echo "unknown command: $cmd" >&2; exit 2 ;;
esac
