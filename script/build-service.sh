#!/usr/bin/env bash
# Jnana build service: the ONE process that builds the workspace.
#
# Code owners never run cargo. When a coherent chunk of work is ready they
# request a build:      touch .build/queue/<owner>
# The service waits until requests stop arriving (debounce), then runs a single
# whole-workspace check — always the same command, so Cargo's feature
# resolution and cache stay identical between builds (per-crate `-p` builds
# resolve different features and recompile shared dependencies).
#
# Results:
#   .build/status            ok|fail, time, duration, owners included
#   .build/last.log          full output of the last run
#   .build/out/<crate>.txt   diagnostics for one crate (empty = clean)
#   .build/done/<owner>      written when that owner's request was built
#
# Build right now, skipping the quiet period and the minimum gap (the same
# plain check, with whatever else is queued): touch .build/queue/now
# Quick check without the test targets (libraries and binaries only), when
# nothing else is queued: touch .build/queue/lib  (add `now` to skip the waits)
# A full `cargo build` (binary) runs only on request: touch .build/queue/full
# Unit tests: touch .build/queue/tests (whole workspace; step ends only),
# .build/queue/test-<crate> (one crate, per ticket). Live DB tests: touch .build/queue/live
# Neither renders a board PNG: test-mocks draws every board headlessly (no
# GPU, no file). Board PNGs only on request, into target/shots:
#   touch .build/queue/shots-<board>   that board (prefix match: shots-q23 is
#                                      every q23 board); more ids may be
#                                      written into the file, one per line
#   touch .build/queue/shots-all       every board (or a `shots` file, empty)
# Output: .build/shots.log (an `ok <board> (<theme>) … <file>` line per PNG)
# and shots=ok|fail in .build/status.
# The QA app (release-local, bundled and dev-signed as dist/Jnana.app):
# echo <version> > .build/queue/release (empty: the workspace version + "-local");
# its output goes to .build/release.log.
set -u
cd "$(dirname "$0")/.."
# Portable across Linux (GNU) and macOS (BSD) tools.
if stat -c %Y . >/dev/null 2>&1; then mtime() { stat -c %Y "$@"; }; else mtime() { stat -f %m "$@"; }; fi
now_iso() { date -u +%Y-%m-%dT%H:%M:%SZ; }
if ! command -v timeout >/dev/null 2>&1; then
  # macOS has no `timeout`: run without a limit (accepts and drops the GNU options).
  timeout() { while [ "${1#-}" != "$1" ]; do shift; done; shift; "$@"; }
fi
B=.build
mkdir -p "$B/queue" "$B/out" "$B/done"
DEBOUNCE=${DEBOUNCE:-45}
# Minimum gap between two consecutive builds. Requests that arrive in the
# meantime are batched into the next build, so frequent small requests cannot
# turn into a build per edit. `full`, `tests` and `live` are not delayed by it.
MIN_GAP=${MIN_GAP:-180}
last_build=0

while true; do
  # Wait for at least one request.
  while [ -z "$(ls -A "$B/queue" 2>/dev/null)" ]; do sleep 3; done
  # Debounce: wait until no new request for $DEBOUNCE seconds, unless `now`
  # was requested (touch .build/queue/now): then build at once.
  while [ ! -e "$B/queue/now" ]; do
    newest=$(mtime "$B"/queue/* 2>/dev/null | sort -n | tail -1)
    [ $(( $(date +%s) - ${newest:-0} )) -ge "$DEBOUNCE" ] && break
    sleep 3
  done

  # Rate limit plain checks: wait until MIN_GAP has passed since the last build
  # unless a full build, a test run or `now` was requested.
  if ! ls "$B/queue" | grep -qE '^(now|full|release|tests|live|test-[a-z]+|shots(-.+)?)$'; then
    while [ $(( $(date +%s) - last_build )) -lt "$MIN_GAP" ]; do
      ls "$B/queue" | grep -qE '^(now|full|release|tests|live|test-[a-z]+|shots(-.+)?)$' && break
      sleep 3
    done
  fi

  owners=$(ls "$B/queue" | tr '\n' ' ')
  release_version=$(cat "$B/queue/release" 2>/dev/null | tr -d '[:space:]')
  # Boards to render: each shots-<id> file's id and the ids written in it;
  # `shots` or `shots-all` is every board.
  shots_ids=""
  for f in "$B"/queue/shots "$B"/queue/shots-*; do
    [ -e "$f" ] || continue
    id=$(basename "$f"); id=${id#shots}; id=${id#-}
    shots_ids="$shots_ids ${id:-all} $(tr -s '[:space:]' ' ' < "$f")"
  done
  echo "$shots_ids" | tr ' ' '\n' | grep -qx all && shots_ids=all
  rm -f "$B"/queue/*
  start=$(date +%s)
  echo "running $(now_iso) for: $owners" > "$B/status"

  # --keep-going: one owner's broken crate never hides the diagnostics of the
  # crates that don't depend on it (scheduling only; fingerprints are unchanged).
  # Exact tokens, as `release` below: grep -w would also match a request
  # such as shots-full (a hyphen is a word boundary).
  if [[ " $owners " == *" full "* ]]; then
    cmd=(cargo build --workspace --keep-going --message-format=short)
  elif [[ " $owners " == *" lib "* ]] && [ "$(echo "$owners" | tr ' ' '\n' | grep -vxE 'lib|now|' | wc -l)" -eq 0 ]; then
    # `lib`: a quick check of libraries and binaries only, with no test
    # targets (touch .build/queue/lib). Used alone; any other request in the
    # same round gets the full --all-targets check below.
    cmd=(cargo check --workspace --keep-going --message-format=short)
  else
    cmd=(cargo check --workspace --all-targets --keep-going --message-format=short)
  fi
  "${cmd[@]}" > "$B/last.log" 2>&1
  rc=$?
  # A local macOS binary is signed with the dev identity (script/sign-dev.sh,
  # not committed) so the keychain keeps trusting rebuilt binaries.
  if [ $rc -eq 0 ] && [[ " $owners " == *" full "* ]] && [ -x script/sign-dev.sh ]; then
    script/sign-dev.sh >> "$B/last.log" 2>&1 || true
  fi

  # Test requests run after the check, in the same (already warm) cache, and
  # independently of the check's result (another crate's error must not block
  # the db tests). Their outcome is written to tests.log / live.log + status.
  #   tests -> unit tests of every crate that compiles
  #   test-<crate> -> tests of one crate (per-ticket runs; the full suite is for step ends)
  #   live  -> jnana-db live integration tests against the local servers
  extra=""; test_logs=""
  # release -> the QA app: release-local profile for this Mac, bundled and
  # signed by script/bundle-macos.sh into dist/Jnana.app (and its zip).
  # Exact token: grep -w would also match owners such as "qa-release".
  if [[ " $owners " == *" release "* ]]; then
    v=${release_version:-$(grep -m1 '^version' Cargo.toml | cut -d'"' -f2)-local}
    t=$(uname -m | sed 's/arm64/aarch64/')-apple-darwin
    { cargo build --profile release-local -p jnana --target "$t" && PROFILE=release-local script/bundle-macos.sh "$t" "$v"; } > "$B/release.log" 2>&1
    extra="$extra release=$([ $? -eq 0 ] && echo ok || echo fail)"
  fi
  if [[ " $owners " == *" tests "* ]]; then
    timeout --kill-after=10 ${TEST_TIMEOUT:-600} cargo test --workspace --lib --bins --tests --no-fail-fast --message-format=short > "$B/tests.log" 2>&1
    extra="$extra tests=$([ $? -eq 0 ] && echo ok || echo fail)"; test_logs="$test_logs $B/tests.log"
  fi
  # test-<crate> -> unit and integration tests of that one crate only (jnana-<crate>)
  for t in $(echo "$owners" | tr ' ' '\n' | grep '^test-' || true); do
    crate=${t#test-}
    pkg="jnana-$crate"; [ "$crate" = app ] && pkg=jnana   # the app crate's package is `jnana`
    timeout --kill-after=10 ${TEST_TIMEOUT:-600} cargo test -p "$pkg" --lib --bins --tests --no-fail-fast --message-format=short -- --skip keychain > "$B/$t.log" 2>&1
    extra="$extra $t=$([ $? -eq 0 ] && echo ok || echo fail)"; test_logs="$test_logs $B/$t.log"
  done
  # shots-<board> / shots-all -> the named boards' PNGs in target/shots
  # (crates/mocks/tests/boards.rs; it renders nothing unless named).
  if [ -n "$(echo "$shots_ids" | tr -d '[:space:]')" ]; then
    # shellcheck disable=SC2086 # the ids are words
    timeout --kill-after=10 ${TEST_TIMEOUT:-600} cargo test -p jnana-mocks --test boards --message-format=short -- $shots_ids > "$B/shots.log" 2>&1
    extra="$extra shots=$([ $? -eq 0 ] && echo ok || echo fail)"; test_logs="$test_logs $B/shots.log"
  fi
  if [[ " $owners " == *" live "* ]]; then
    # A debug live test's own frame is ~1 MB; the 2 MB default overflows.
    RUST_MIN_STACK=8388608 JNANA_LIVE_TESTS=1 timeout --kill-after=10 ${LIVE_TIMEOUT:-180} cargo test -p jnana-db --no-fail-fast --test live --test console_live -- --test-threads=1 --nocapture > "$B/live.log" 2>&1
    extra="$extra live=$([ $? -eq 0 ] && echo ok || echo fail)"; test_logs="$test_logs $B/live.log"
  fi
  # Test binaries are ~1-1.5 GB each and a full run leaves ~20 GB in
  # target/debug/deps, which fills the disk long before the 12 h prune. Once a
  # run's results are in its log, delete exactly the binaries that run executed
  # (the "Running ... (target/debug/deps/<name>-<hash>)" lines), never the app
  # binary itself; the next run rebuilds only those test targets, not the
  # dependencies. KEEP_TEST_BINS=1 keeps them (e.g. to rerun one by hand).
  if [ -n "$test_logs" ] && [ "${KEEP_TEST_BINS:-0}" != 1 ]; then
    app_inode=$(stat -c %i target/debug/jnana 2>/dev/null || echo none)
    freed=0; n=0
    for bin in $(grep -hoE '\(target/debug/deps/[A-Za-z0-9_]+-[0-9a-f]{16}\)' $test_logs | tr -d '()' | sort -u); do
      [ -f "$bin" ] || continue
      [ "$(stat -c %i "$bin")" = "$app_inode" ] && continue
      size=$(stat -c %s "$bin"); echo "$(now_iso) removed $bin $size" >> "$B/clean-tests.log"
      rm -f -- "$bin" && freed=$((freed + size)) && n=$((n + 1))
    done
    if [ $n -gt 0 ]; then echo "cleaned $n test binaries, $((freed / 1048576)) MB"; fi
  fi

  # Test runs relink target/debug/jnana (integration tests use the binary) with
  # an ad-hoc signature, which makes the app block on a keychain prompt. Re-sign
  # whenever the binary is no longer dev-signed.
  if [ -x script/sign-dev.sh ] && [ -f target/debug/jnana ] \
     && codesign -dv target/debug/jnana 2>&1 | grep -q 'Signature=adhoc'; then
    script/sign-dev.sh >> "$B/last.log" 2>&1 || true
  fi

  # Split diagnostics per crate (by source path).
  for dir in crates/*/; do
    crate=$(basename "$dir")
    grep -E "^crates/$crate/" "$B/last.log" > "$B/out/$crate.txt" || true
  done
  errors=$(grep -cE '^(crates/.*: )?error' "$B/last.log" || true)
  warnings=$(grep -cE ': warning' "$B/last.log" || true)
  state=$([ $rc -eq 0 ] && echo ok || echo fail)
  echo "$state $(now_iso) $(($(date +%s) - start ))s errors=$errors warnings=$warnings cmd='${cmd[*]}'$extra owners: $owners" > "$B/status"
  for o in $owners; do cp "$B/status" "$B/done/$o"; done
  echo "$(cat "$B/status")"
  last_build=$(date +%s)

  # Between builds (nothing compiling), prune stale workspace build output so
  # target/ stops growing (script/prune-target.sh; dependencies are never
  # touched). At most once per PRUNE_EVERY seconds; PRUNE_EVERY=0 turns it off.
  if [ "${PRUNE_EVERY:-3600}" -gt 0 ] && [ $(( $(date +%s) - ${last_prune:-0} )) -ge "${PRUNE_EVERY:-3600}" ]; then
    PRUNE_HOURS=${PRUNE_HOURS:-2} script/prune-target.sh > "$B/prune.log" 2>&1 || true
    tail -1 "$B/prune.log"
    last_prune=$(date +%s)
  fi
done
