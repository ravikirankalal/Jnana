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
# A full `cargo build` (binary) runs only on request: touch .build/queue/full
set -u
cd "$(dirname "$0")/.."
B=.build
mkdir -p "$B/queue" "$B/out" "$B/done"
DEBOUNCE=${DEBOUNCE:-20}

while true; do
  # Wait for at least one request.
  while [ -z "$(ls -A "$B/queue" 2>/dev/null)" ]; do sleep 3; done
  # Debounce: wait until no new request for $DEBOUNCE seconds.
  while true; do
    newest=$(stat -c %Y "$B"/queue/* 2>/dev/null | sort -n | tail -1)
    [ $(( $(date +%s) - ${newest:-0} )) -ge "$DEBOUNCE" ] && break
    sleep 3
  done

  owners=$(ls "$B/queue" | tr '\n' ' ')
  rm -f "$B"/queue/*
  start=$(date +%s)
  echo "running $(date -Is) for: $owners" > "$B/status"

  if echo "$owners" | grep -qw full; then
    cmd=(cargo build --workspace --message-format=short)
  else
    cmd=(cargo check --workspace --all-targets --message-format=short)
  fi
  "${cmd[@]}" > "$B/last.log" 2>&1
  rc=$?

  # Split diagnostics per crate (by source path).
  for dir in crates/*/; do
    crate=$(basename "$dir")
    grep -E "^crates/$crate/" "$B/last.log" > "$B/out/$crate.txt" || true
  done
  errors=$(grep -cE '^(crates/.*: )?error' "$B/last.log" || true)
  warnings=$(grep -cE ': warning' "$B/last.log" || true)
  state=$([ $rc -eq 0 ] && echo ok || echo fail)
  echo "$state $(date -Is) $(( $(date +%s) - start ))s errors=$errors warnings=$warnings cmd='${cmd[*]}' owners: $owners" > "$B/status"
  for o in $owners; do cp "$B/status" "$B/done/$o"; done
  echo "$(cat "$B/status")"
done
