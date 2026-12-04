#!/usr/bin/env bash
# Prunes stale build output from target/ so the shared cache stops growing.
#
# Every rebuild of a workspace crate leaves its earlier artifacts behind
# (new hashes for test binaries, rlibs, incremental sessions, object files),
# and Cargo never removes them: target/ reached 100 GB in a few days. This
# removes only what the workspace's own crates left behind; framework and
# crates.io dependencies (the ~20-minute rebuild) are never touched, so the
# worst case is a one-off recompile of a workspace crate (minutes).
#
# What goes, when older than PRUNE_HOURS (default 12):
#   - target/debug/incremental/<dir>   incremental caches (workspace crates only)
#   - target/debug/deps/*.rcgu.o       object files of workspace crates
#   - target/debug/deps/<artifact>     a workspace artifact (test binary, rlib,
#                                      rmeta, .d) that a newer one of the same
#                                      name and kind has replaced
#
#   script/prune-target.sh             delete
#   script/prune-target.sh --dry-run   print what would go and its size
#
# The build service runs it between builds (never during one), at most once
# per PRUNE_EVERY seconds. Run by hand only while no build is running.
set -euo pipefail
cd "$(dirname "$0")/.."
ROOT=$PWD
DRY=0
[ "${1:-}" = "--dry-run" ] && DRY=1
HOURS=${PRUNE_HOURS:-12}
MINUTES=$((HOURS * 60))
D=$ROOT/target/debug
[ -d "$D/deps" ] || exit 0

# Workspace names as Cargo spells them in file names: every package under
# crates/ (vendored ones included) and every integration-test target.
names=$(
  {
    find crates -name Cargo.toml -not -path '*/target/*' -exec sed -n 's/^name *= *"\(.*\)"/\1/p' {} +
    find crates -path '*/tests/*.rs' -not -path '*/target/*' -exec basename {} .rs \;
  } | tr '-' '_' | sort -u | paste -sd'|' -
)
[ -n "$names" ] || exit 0
pattern="^(lib)?($names)-[0-9a-f]{16}"

list=$(mktemp)
trap 'rm -f "$list"' EXIT

# Superseded artifacts: newest first per name+kind; every later one is stale.
ls -t "$D/deps" | grep -E "$pattern" | grep -v '\.rcgu\.o$' \
  | awk -v dir="$D/deps" '{ key = $0; sub(/-[0-9a-f]{16}/, "", key); if (seen[key]++) print dir "/" $0 }' \
  | while IFS= read -r f; do [ -n "$(find "$f" -maxdepth 0 -mmin +"$MINUTES" 2>/dev/null)" ] && echo "$f"; done >> "$list" || true
# Object files of workspace crates (hard links into the incremental caches).
find "$D/deps" -maxdepth 1 -type f -name '*.rcgu.o' -mmin +"$MINUTES" | grep -E "/deps/($names)-[0-9a-f]{16}\." >> "$list" || true
# Incremental caches (only workspace crates have them).
[ -d "$D/incremental" ] && find "$D/incremental" -mindepth 1 -maxdepth 1 -type d -mmin +"$MINUTES" >> "$list" || true

# Never act on anything outside target/debug/{deps,incremental}.
grep -E "^$D/(deps|incremental)/[^/]+$" "$list" > "$list.ok" || true
mv "$list.ok" "$list"
count=$(wc -l < "$list" | tr -d ' ')
[ "$count" -gt 0 ] || { echo "prune: nothing older than ${HOURS}h to remove"; exit 0; }
kb=$(tr '\n' '\0' < "$list" | xargs -0 du -sk | awk '{ s += $1 } END { print s }')
if [ "$DRY" -eq 1 ]; then
  cat "$list"
  echo "prune (dry run): $count paths, $((kb / 1024 / 1024)) GB (hard links counted once per path)"
else
  tr '\n' '\0' < "$list" | xargs -0 rm -rf --
  echo "prune: removed $count paths, about $((kb / 1024 / 1024)) GB"
fi
