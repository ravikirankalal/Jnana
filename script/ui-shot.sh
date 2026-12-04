#!/usr/bin/env bash
# Drive the running Jnana window for verification screenshots, waiting on
# conditions instead of fixed sleeps.
#
#   script/ui-shot.sh start <display> <config-dir> [scale]   start Xvfb if needed and the app; returns when its window exists
#   script/ui-shot.sh settle <display>                        return once two consecutive frames are identical (max ~5 s)
#   script/ui-shot.sh click <display> <x> <y> [button]        click, then settle
#   script/ui-shot.sh key <display> <keys...>                 xdotool key, then settle
#   script/ui-shot.sh type <display> <text>                   type text, then settle
#   script/ui-shot.sh move <display> <x> <y>                  move the pointer (hover), then settle
#   script/ui-shot.sh wait-log <display> <regex> [timeout-s]  wait for a new app log line matching an
#                                                             extended regex (lines after the previous
#                                                             match only; default 20 s), then settle
#   script/ui-shot.sh shot <display> <file.png>               settle, then capture the screen
#   script/ui-shot.sh stop <display>                          stop the app started on that display
#
# Coordinates are screen pixels (at scale 2, logical × 2).
set -euo pipefail
cd "$(dirname "$0")/.."

cmd=${1:?command}; disp=${2:?display}; shift 2
export DISPLAY=$disp

frame() { import -window root -depth 8 rgb:- 2>/dev/null | md5sum | cut -d' ' -f1; }

# The config dir (and so the log) of the app started on this display.
app_cfg() {
  local p
  for p in $(pgrep -f target/debug/jnana || true); do
    # grep -z reads the NUL-separated environ directly (a pipe from tr could
    # die of SIGPIPE when grep -q stops early, failing under pipefail).
    if grep -qzx "DISPLAY=$disp" /proc/"$p"/environ 2>/dev/null; then
      grep -az '^JNANA_CONFIG_DIR=' /proc/"$p"/environ | tr -d '\0' | sed 's/^JNANA_CONFIG_DIR=//'
      return 0
    fi
  done
  return 1
}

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
    rm -f "$cfg/.logpos-${disp#:}"
    GPUI_X11_SCALE_FACTOR=$scale JNANA_NO_KEYCHAIN=1 JNANA_NO_SPLASH=1 JNANA_CONFIG_DIR=$cfg \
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
  move) xdotool mousemove "$1" "$2"; settle ;;
  wait-log)
    re=${1:?regex}; timeout=${2:-20}
    cfg=$(app_cfg) || { echo "wait-log: no app running on $disp" >&2; exit 1; }
    log=$cfg/app-${disp#:}.log; posf=$cfg/.logpos-${disp#:}
    pos=$(cat "$posf" 2>/dev/null || echo 0)
    for _ in $(seq 1 $((timeout * 10))); do
      # Only complete lines count: a line still being written has no newline yet.
      n=$(tail -n +$((pos + 1)) "$log" | grep -nE -m1 -- "$re" | cut -d: -f1 || true)
      if [ -n "$n" ]; then echo $((pos + n)) >"$posf"; settle; exit 0; fi
      sleep 0.1
    done
    echo "wait-log: no line matching '$re' within ${timeout}s in $log" >&2
    exit 1
    ;;
  shot) settle; import -window root "${1:?file}" ;;
  stop)
    for p in $(pgrep -f target/debug/jnana || true); do
      grep -qzx "DISPLAY=$disp" /proc/"$p"/environ 2>/dev/null && kill "$p" && stopped="${stopped:-} $p"
    done
    # Return once those processes are gone (max ~10 s), so a following start
    # cannot mistake the closing window for its own.
    for p in ${stopped:-}; do
      for _ in $(seq 1 100); do kill -0 "$p" 2>/dev/null || break; sleep 0.1; done
    done
    ;;
  *) echo "unknown command: $cmd" >&2; exit 2 ;;
esac
