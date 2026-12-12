#!/usr/bin/env bash
# Visual regression suite: drives the real app (target/debug/jnana, never built
# here) through the scenarios in tests/visual/scenarios/ against a freshly
# seeded Postgres database and compares 2x screenshots with the goldens in
# tests/visual/golden/. See docs/testing/README.md.
#
#   script/regress.sh                 run every scenario, dark and light
#   script/regress.sh --update        re-record the goldens (all, or the named ones)
#   script/regress.sh copy-menu raw-  run only scenarios whose name starts with one of these
#
# Environment (all optional):
#   REGRESS_DISPLAY   X display to use (default :93; started by ui-shot.sh if absent)
#   REGRESS_OUT       results directory (default tests/visual/results)
#   REGRESS_THEMES    themes to run (default "dark light"; a scenario may narrow it)
#   REGRESS_FUZZ      per-pixel colour tolerance for compare (default 3%)
#   REGRESS_PIXELS    differing pixels allowed per shot (default 200, of 5.2 M)
#   REGRESS_NO_DB=1   skip the database reset (it must already be seeded)
#   PGHOST PGPORT PGUSER PGPASSWORD   server for the jnana_regress database
#                     (default localhost 5432 postgres jnana)
set -euo pipefail
cd "$(dirname "$0")/.."
ROOT=$PWD

UPDATE=0
FILTERS=()
for arg in "$@"; do
  case "$arg" in
    --update) UPDATE=1 ;;
    -h|--help) sed -n '2,21p' "$0"; exit 0 ;;
    -*) echo "unknown option: $arg" >&2; exit 2 ;;
    *) FILTERS+=("$arg") ;;
  esac
done

DISP=${REGRESS_DISPLAY:-:93}
OUT=${REGRESS_OUT:-$ROOT/tests/visual/results}
FUZZ=${REGRESS_FUZZ:-3%}
PIXELS=${REGRESS_PIXELS:-200}
THEMES=${REGRESS_THEMES:-dark light}
SCALE=2
VIS=$ROOT/tests/visual
SHOT=$ROOT/script/ui-shot.sh
export PGHOST=${PGHOST:-localhost} PGPORT=${PGPORT:-5432} PGUSER=${PGUSER:-postgres} PGPASSWORD=${PGPASSWORD:-jnana}

for tool in Xvfb xdotool xwininfo import convert compare psql; do
  command -v "$tool" >/dev/null || { echo "regress: missing $tool" >&2; exit 2; }
done
[ -x target/debug/jnana ] || { echo "regress: target/debug/jnana not built" >&2; exit 2; }

started=$(date +%s)
rm -rf "$OUT"; mkdir -p "$OUT"
WORK=$(mktemp -d "${TMPDIR:-/tmp}/jnana-regress.XXXXXX")
trap '"$SHOT" stop "$DISP" >/dev/null 2>&1 || true; rm -rf "$WORK"' EXIT

# --- Database: a dedicated database, rebuilt from the seed plus fixtures ----
if [ "${REGRESS_NO_DB:-0}" != 1 ]; then
  echo "regress: seeding jnana_regress on $PGHOST:$PGPORT"
  psql -qX -d postgres -v ON_ERROR_STOP=1 \
    -c "DROP DATABASE IF EXISTS jnana_regress WITH (FORCE)" \
    -c "CREATE DATABASE jnana_regress" \
    -c "ALTER DATABASE jnana_regress SET timezone TO 'UTC'" >/dev/null
  psql -qX -d jnana_regress -v ON_ERROR_STOP=1 -c "SET client_min_messages = warning" \
    -f dev/seed_postgres.sql -f "$VIS/fixtures/postgres.sql" >/dev/null
fi

# --- Scenario DSL (coordinates are logical px relative to the window) -------
WIN_X=0 WIN_Y=0 WIN_W=0 WIN_H=0
# Pixels are ignored inside these rectangles (logical x,y,w,h) in every shot:
# the status bar's backend pid, whose width also moves "Auto-commit".
GLOBAL_MASKS=(380,876,160,24)

source "$VIS/masks.sh"

sx() { echo $((WIN_X + SCALE * $1)); }
sy() { echo $((WIN_Y + SCALE * $1)); }

config() { CONFIG=$1; }
themes() { local t; SCENARIO_THEMES=(); for t in "$@"; do SCENARIO_THEMES+=("$t"); done; }

# Fresh config dir from tests/visual/config/<config>, theme set, app started,
# then (with connections) wait until the first schema listing has loaded.
start() {
  local cfg=$WORK/cfg-$NAME-$THEME
  rm -rf "$cfg"; cp -r "$VIS/config/$CONFIG" "$cfg"
  sed -i "s/\"theme\": *\"[a-z]*\"/\"theme\": \"$THEME\"/" "$cfg/preferences.json"
  # Scripts autosave as soon as an editor is typed into: keep them in a
  # fresh Jnana folder of this run, never in ~/Documents/Jnana, so the tab
  # title stays "Query 1.sql" run after run.
  mkdir -p "$cfg/scripts"
  printf '{ "save_new": "jnana_folder", "root": "%s" }\n' "$cfg/scripts" >"$cfg/scripts.json"
  DISPLAY=$DISP xdotool mousemove 0 0 2>/dev/null || true
  # UTC timestamps, a fixed locale, every statement in the log (wait_log),
  # and only the fonts in tests/visual/fonts.conf besides the embedded ones.
  # JNANA_NO_DISCOVERY: the start view lists only the config's connections,
  # never what this computer happens to run (ports, Docker, environment).
  TZ=UTC LANG=C.UTF-8 JNANA_LOG=debug JNANA_NO_DISCOVERY=1 FONTCONFIG_FILE=$VIS/fonts.conf \
    "$SHOT" start "$DISP" "$cfg" "$SCALE"
  local geo
  geo=$(DISPLAY=$DISP xwininfo -root -children | grep -oE '[0-9]{3,}x[0-9]{3,}\+[0-9]+\+[0-9]+' | head -1)
  [ -n "$geo" ] || { echo "no app window" >&2; return 1; }
  WIN_W=${geo%%x*}; geo=${geo#*x}; WIN_H=${geo%%+*}; geo=${geo#*+}; WIN_X=${geo%%+*}; WIN_Y=${geo#*+}
  if [ "$WIN_W" != 2880 ] || [ "$WIN_H" != 1800 ]; then
    echo "window is ${WIN_W}x${WIN_H}, expected 2880x1800 (is $DISP a 3200x2000 Xvfb?)" >&2; return 1
  fi
  if grep -q '"engine"' "$cfg/connections.json"; then
    # Since phase 11f a launch shows the start view and connects nothing by
    # itself: Enter in its focused Find field connects the selected (first)
    # row, as a user would.
    "$SHOT" key "$DISP" Return
    wait_log 'c\.relkind::text, c\.reltuples'
  fi
  park
}

# The pointer rests on an empty stretch of the title bar between steps, so no
# hover state or tooltip depends on where the last click happened. Clicks
# return it there in the same xdotool call and then wait for one settled frame.
PARK=(700 16)
xdo() { DISPLAY=$DISP xdotool "$@"; }
park() { "$SHOT" move "$DISP" "$(sx "${PARK[0]}")" "$(sy "${PARK[1]}")"; }
hover() { "$SHOT" move "$DISP" "$(sx "$1")" "$(sy "$2")"; }
press() {  # press <button> <x> <y> [xdotool click options]
  local b=$1 x y; x=$(sx "$2"); y=$(sy "$3"); shift 3
  local px py; px=$(sx "${PARK[0]}"); py=$(sy "${PARK[1]}")
  xdo mousemove "$x" "$y" click "$@" "$b" mousemove "$px" "$py"
  "$SHOT" settle "$DISP"
  # GPUI updates hover on pointer motion: if the click changed the layout
  # (a menu closed, a panel moved) after the pointer left, whatever landed
  # under the click point can keep a stale hover. Nudge the pointer once the
  # frame has settled so hover is recomputed against the final layout.
  xdo mousemove $((px + 2)) "$py" mousemove "$px" "$py"
  "$SHOT" settle "$DISP"
}
click() { press 1 "$1" "$2"; }
rclick() { press 3 "$1" "$2"; }
# Double-click: the pointer must rest on the row first or the first click
# only counts as entering it.
dclick() { hover "$1" "$2"; press 1 "$1" "$2" --repeat 2 --delay 80; }
shift_click() { xdo keydown shift; press 1 "$1" "$2"; xdo keyup shift; }
key() { "$SHOT" key "$DISP" "$@"; }
type_text() { "$SHOT" type "$DISP" "$*"; }
# Wait for the app to log a statement (JNANA_LOG=debug logs each one's first line).
wait_log() { "$SHOT" wait-log "$DISP" "$@"; }

# shot <name> [crop=x,y,w,h] [x,y,w,h ...]: capture the window, blank the
# masks, keep only the crop (when given), compare with the golden.
shot() {
  local name=$1; shift
  local crop=()
  if [[ "${1:-}" == crop=* ]]; then
    local cx cy cw ch
    IFS=, read -r cx cy cw ch <<<"${1#crop=}"; shift
    crop=(-crop "$((SCALE * cw))x$((SCALE * ch))+$((SCALE * cx))+$((SCALE * cy))" +repage)
  fi
  local id=$NAME/$THEME-$name
  local raw=$WORK/raw.png actual=$WORK/actual.png golden=$VIS/golden/$id.png
  "$SHOT" shot "$DISP" "$raw"
  local draw=() m x y w h
  for m in "${GLOBAL_MASKS[@]}" "$@"; do
    IFS=, read -r x y w h <<<"$m"
    draw+=(-draw "rectangle $((SCALE * x)),$((SCALE * y)),$((SCALE * (x + w) - 1)),$((SCALE * (y + h) - 1))")
  done
  convert "$raw" -crop "${WIN_W}x${WIN_H}+${WIN_X}+${WIN_Y}" +repage -fill '#ff00ff' "${draw[@]}" "${crop[@]}" -strip "png24:$actual"
  if [ "$UPDATE" = 1 ]; then
    mkdir -p "$(dirname "$golden")"
    cp "$actual" "$golden"
    echo "$golden" >>"$WORK/recorded"
    echo "  recorded $id"
    return 0
  fi
  local dir=$OUT/$NAME
  if [ ! -f "$golden" ]; then
    mkdir -p "$dir"; cp "$actual" "$dir/$THEME-$name.actual.png"
    echo "  FAIL $id: no golden (record it with --update)"; echo "$id" >>"$FAILURES"; return 0
  fi
  local diff
  diff=$(compare -metric AE -fuzz "$FUZZ" "$golden" "$actual" "$WORK/diff.png" 2>&1 >/dev/null || true)
  if [[ "$diff" =~ ^[0-9]+$ ]] && [ "$diff" -le "$PIXELS" ]; then
    echo "  ok   $id ($diff px)"
  else
    mkdir -p "$dir"
    cp "$actual" "$dir/$THEME-$name.actual.png"
    cp "$golden" "$dir/$THEME-$name.golden.png"
    [ -f "$WORK/diff.png" ] && cp "$WORK/diff.png" "$dir/$THEME-$name.diff.png"
    echo "  FAIL $id: $diff px differ (allowed $PIXELS at fuzz $FUZZ) -> $dir/"
    echo "$id" >>"$FAILURES"
  fi
  rm -f "$WORK/diff.png"
}

# --- Run ---------------------------------------------------------------------
FAILURES=$WORK/failures
: >"$FAILURES"
selected() {
  [ ${#FILTERS[@]} -eq 0 ] && return 0
  local f; for f in "${FILTERS[@]}"; do [[ "$1" == "$f"* ]] && return 0; done
  return 1
}

for file in "$VIS"/scenarios/*.sh; do
  NAME=$(basename "$file" .sh)
  selected "$NAME" || continue
  # The scenario's own theme list (a `themes` line), else the default.
  SCENARIO_THEMES=()
  eval "$(grep -E '^themes ' "$file" || true)"
  [ ${#SCENARIO_THEMES[@]} -gt 0 ] || read -ra SCENARIO_THEMES <<<"$THEMES"
  for THEME in "${SCENARIO_THEMES[@]}"; do
    [[ " $THEMES " == *" $THEME "* ]] || continue
    t0=$(date +%s%N)
    echo "scenario $NAME ($THEME)"
    CONFIG=default
    # Each scenario runs in a subshell with errexit, so a failing step (a wait
    # that times out, a missing window) ends it; the screen and app log at
    # that moment are kept for diagnosis. (Not inside `if`, which would
    # disable errexit.)
    set +e
    ( set -e; source "$file" )
    rc=$?
    set -e
    if [ $rc -ne 0 ]; then
      mkdir -p "$OUT/$NAME"
      DISPLAY=$DISP import -window root "$OUT/$NAME/$THEME-error.png" 2>/dev/null || true
      cp "$WORK/cfg-$NAME-$THEME/app-${DISP#:}.log" "$OUT/$NAME/$THEME-app.log" 2>/dev/null || true
      echo "  FAIL $NAME/$THEME: a step failed (screen and app log in $OUT/$NAME/)"
      echo "$NAME/$THEME (step failed)" >>"$FAILURES"
    fi
    "$SHOT" stop "$DISP"
    t1=$(date +%s%N)
    echo "  $(( (t1 - t0) / 1000000 )) ms"
  done
done

total=$(( $(date +%s) - started ))
SHOTS=$(find "$VIS/golden" -name '*.png' 2>/dev/null | wc -l)
if [ "$UPDATE" = 1 ]; then
  # Optimised PNGs (lossless), four at a time.
  if command -v optipng >/dev/null && [ -s "$WORK/recorded" ]; then
    xargs -P 4 -n 1 optipng -quiet -o2 -strip all <"$WORK/recorded"
  else
    echo "regress: optipng not installed; goldens left unoptimised" >&2
  fi
  total=$(( $(date +%s) - started ))
  echo "regress: goldens recorded in ${total}s ($(du -sh "$VIS/golden" | cut -f1) in $SHOTS files)"
  exit 0
fi
if [ -s "$FAILURES" ]; then
  echo "regress: $(wc -l <"$FAILURES") failure(s) in ${total}s; actual/golden/diff images in $OUT"
  sed 's/^/  /' "$FAILURES" | tee "$OUT/failures.txt"
  exit 1
fi
echo "regress: all shots match in ${total}s"
