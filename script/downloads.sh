#!/usr/bin/env bash
# Report how often Jnana's release files were downloaded. Read-only: it only
# makes GET requests to GitHub's REST API and writes to stdout. Needs `gh`
# (signed in) and `jq`. What the numbers mean: docs/DOWNLOADS.md.
#
#   script/downloads.sh          table per version, then repo traffic
#   script/downloads.sh --csv    one dated row per version, to keep as history
set -euo pipefail

REPO="ravikirankalal/Jnana"
MODE=table
case "${1:-}" in
  "") ;;
  --csv) MODE=csv ;;
  *) echo "usage: script/downloads.sh [--csv]" >&2; exit 2 ;;
esac

releases=$(gh api --paginate "repos/$REPO/releases?per_page=100" | jq -s 'add')

# zip, sha256 and manifest counts per release, oldest first. A release without
# a manifest predates the in-app updater, shown as -1.
rows=$(jq -r '
  def count(suffix): [.assets[] | select(.name | endswith(suffix)) | .download_count] | add;
  map(select(.draft | not)) | sort_by(.published_at)[]
  | [.tag_name, .published_at[0:10], (count(".zip") // 0), (count(".zip.sha256") // 0), (count(".update") // -1)]
  | @tsv' <<<"$releases")

if [ "$MODE" = csv ]; then
  echo "taken_utc,version,published,zip,sha256,update_manifest"
  now=$(date -u +%Y-%m-%dT%H:%MZ)
  awk -F'\t' -v now="$now" '{ printf "%s,%s,%s,%d,%d,%s\n", now, $1, $2, $3, $4, ($5 < 0 ? "" : $5) }' <<<"$rows"
  exit 0
fi

echo "Release downloads, $(date -u '+%Y-%m-%d %H:%M UTC') (includes our own and CI's)"
awk -F'\t' '
  BEGIN { printf "%-18s %-11s %5s %7s %8s %7s\n", "version", "published", "zip", "sha256", "manifest", "other~" }
  {
    upd = $5 < 0 ? 0 : $5
    other = $3 - $4 - upd; if (other < 0) other = 0
    printf "%-18s %-11s %5d %7d %8s %7d\n", $1, $2, $3, $4, ($5 < 0 ? "-" : $5), other
    z += $3; s += $4; u += upd; o += other
  }
  END { printf "%-30s %5d %7d %8d %7d\n", "total", z, s, u, o }
' <<<"$rows"
echo "sha256 ~ install script; manifest ~ in-app updates; other~ = zip minus both (browser or manual)."

echo
echo "Repository, last 14 days (not downloads; needs push access)"
traffic() {
  local out
  if out=$(gh api "repos/$REPO/traffic/$1" 2>/dev/null); then
    jq -r "$2" <<<"$out"
  else
    echo "$1: not available"
  fi
}
traffic views '"page views: \(.count) (\(.uniques) unique)"'
traffic clones '"clones: \(.count) (\(.uniques) unique; mostly CI and agent sessions)"'
traffic popular/referrers '"referrers: " + ([.[] | "\(.referrer) \(.count) (\(.uniques) unique)"] | join(", "))'
