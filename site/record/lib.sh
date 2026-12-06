# Shared helpers for recording feature tapes of the product page from the real
# app (target/debug/jnana, never built here). Sourced by record.sh; a clip
# driver (site/record/clips/<clip>.sh) uses only the functions below.
#
# A clip driver defines two functions:
#   clip_prepare   steps before the camera rolls (open a tab, run a warm-up query);
#                  runs at full speed, the page never sees them
#   clip_play      the steps the viewer sees, at human pace
# and may set, at top level:
#   CLIP_CONNECTIONS="pg"          saved connections to seed: pg, maria, oracle (first opens at startup)
#   CLIP_HOLD_MS=1500              how long the last frame holds before the loop restarts
#
# Coordinates are screen pixels at scale 2 (logical x 2), as in script/ui-shot.sh.

REC_ROOT=${REC_ROOT:-$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)}
REC_SHOT=$REC_ROOT/script/ui-shot.sh
REC_DISPLAY=${REC_DISPLAY:-:95}
REC_FPS=${REC_FPS:-10}
REC_CPS=${REC_CPS:-12}          # typing speed, characters per second
export DISPLAY=$REC_DISPLAY
export JNANA_NO_DISCOVERY=1     # never offer discovered databases in a clip

_rec_cfg=""; _rec_ff=""; _rec_geom=""

# --- Config: a fresh settings folder per theme -------------------------------

_rec_profile() {   # _rec_profile <n> <key>: one saved connection as JSON
  case "$2" in
    pg)     printf '{"id":"6a6e616e-0000-4000-8000-00000000000%s","name":"shop","engine":"Postgres","host":"localhost","port":5432,"database":"shop","user":"postgres","password":"jnana","tls":false,"environment":"development"}' "$1" ;;
    maria)  printf '{"id":"6a6e616e-0000-4000-8000-00000000000%s","name":"Staging","engine":"MySql","host":"localhost","port":3306,"database":"shop","user":"jnana","password":"jnana","tls":false,"environment":"staging"}' "$1" ;;
    oracle) printf '{"id":"6a6e616e-0000-4000-8000-00000000000%s","name":"FREEPDB1","engine":"Oracle","host":"localhost","port":1521,"database":"FREEPDB1","user":"jnana","password":"jnana","tls":false,"environment":"development"}' "$1" ;;
    *) echo "record: unknown connection '$2' (pg, maria, oracle)" >&2; return 2 ;;
  esac
}

# rec_config <dir> <light|dark> <connection keys...>
rec_config() {
  local dir=$1 theme=$2 i=1 sep="" k; shift 2
  rm -rf "$dir"; mkdir -p "$dir"
  printf '{ "theme": "%s" }\n' "$theme" >"$dir/preferences.json"
  { printf '['; for k in "$@"; do printf '%s' "$sep"; _rec_profile $i "$k" || return; sep=","; i=$((i + 1)); done; printf ']\n'; } >"$dir/connections.json"
  _rec_cfg=$dir
}

# --- The app -----------------------------------------------------------------

rec_app_start() {   # start the app at scale 2 on REC_DISPLAY with the config from rec_config
  "$REC_SHOT" start "$REC_DISPLAY" "$_rec_cfg" 2
  _rec_geom=$(rec_window_geometry)
}
rec_app_stop() { "$REC_SHOT" stop "$REC_DISPLAY" >/dev/null 2>&1 || true; }

# The app's window as WxH+X+Y (the one top-level window larger than 1x1).
rec_window_geometry() {
  xwininfo -root -children | grep -oE '[0-9]{3,}x[0-9]{3,}\+[0-9]+\+[0-9]+' | head -1
}

# --- The camera --------------------------------------------------------------

# rec_capture_start <frames-dir>: grab the app window (pointer included) at
# REC_FPS as a PNG sequence f000001.png...; returns once the first frame exists.
rec_capture_start() {
  local out=$1 w h x y
  mkdir -p "$out"
  IFS='x+' read -r w h x y <<<"$_rec_geom"
  ffmpeg -nostdin -loglevel error -f x11grab -draw_mouse 1 -framerate "$REC_FPS" \
    -video_size "${w}x${h}" -i "$REC_DISPLAY+$x,$y" -vsync cfr -c:v png "$out/f%06d.png" &
  _rec_ff=$!
  for _ in $(seq 1 100); do [ -s "$out/f000002.png" ] && return 0; sleep 0.05; done
  echo "record: capture did not start" >&2; return 1
}
rec_capture_stop() {
  [ -n "$_rec_ff" ] || return 0
  kill -INT "$_rec_ff" 2>/dev/null || true
  wait "$_rec_ff" 2>/dev/null || true
  _rec_ff=""
}

# --- Human-paced input (what a clip_play uses) -------------------------------

rec_pause() { sleep "${1:-0.6}"; }                         # a beat, in seconds
rec_settle() { "$REC_SHOT" settle "$REC_DISPLAY"; }        # until the screen stops changing
rec_wait_log() { "$REC_SHOT" wait-log "$REC_DISPLAY" "$@"; }   # until the app logs a line (e.g. a statement)

# rec_type <text>: type at REC_CPS characters per second, a little uneven.
rec_type() {
  local text=$1 base=$((1000 / REC_CPS)) i ch
  for ((i = 0; i < ${#text}; i++)); do
    ch=${text:i:1}
    xdotool type --delay 0 -- "$ch"
    # Slightly longer after a space or punctuation, as people type.
    case "$ch" in ' '|','|'.'|'('|')') sleep "0.$(printf '%03d' $((base + 60 + RANDOM % 40)))" ;;
                  *) sleep "0.$(printf '%03d' $((base - 15 + RANDOM % 30)))" ;; esac
  done
}

rec_key() { xdotool key -- "$@"; sleep 0.15; }             # e.g. rec_key ctrl+k; rec_key Return

# rec_move <x> <y> [ms]: glide the pointer there (ease-out), ~400 ms by default.
rec_move() {
  local tx=$1 ty=$2 ms=${3:-400} sx sy n i f
  eval "$(xdotool getmouselocation --shell | sed -n 's/^X=/sx=/p; s/^Y=/sy=/p')"
  n=$((ms / 16)); [ "$n" -lt 1 ] && n=1
  for ((i = 1; i <= n; i++)); do
    # f = 1 - (1 - i/n)^2, in thousandths
    f=$((1000 - (1000 * (n - i) * (n - i)) / (n * n)))
    xdotool mousemove $((sx + (tx - sx) * f / 1000)) $((sy + (ty - sy) * f / 1000))
    sleep 0.016
  done
}
rec_click() { rec_move "$1" "$2" "${4:-400}"; sleep 0.12; xdotool click "${3:-1}"; sleep 0.1; }
rec_dclick() { rec_move "$1" "$2"; sleep 0.12; xdotool click --repeat 2 --delay 90 1; sleep 0.1; }
