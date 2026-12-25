#!/usr/bin/env bash
# Run Code Atlas, a code exploration tool, in a locked-down container, in cloud sessions only.
#
#   run.sh atlas build
#   run.sh atlas <serve|index|query> [-C <worktree>] [args...]
#
# See README.md beside this file.
set -euo pipefail

die() { echo "code-tools: $*" >&2; exit 1; }

# Outside a cloud session, or without Docker: one line, and nothing is touched.
if [ "${CLAUDE_CODE_REMOTE:-}" != "true" ]; then
  echo "code-tools: only cloud sessions run these; nothing was built or started" >&2
  exit 0
fi
if ! docker info >/dev/null 2>&1; then
  echo "code-tools: Docker is not available; nothing was built or started" >&2
  exit 0
fi

usage="usage: run.sh atlas <build|serve|index|query> [-C <worktree>] [args...]"
[ $# -ge 2 ] || die "$usage"
tool=$1
cmd=$2
shift 2
[ "$tool" = atlas ] || die "$usage"

here=$(cd "$(dirname "$0")" && pwd -P)
dockerfile="$here/$tool.Dockerfile"
# The tag follows the Dockerfile, so a new pin is a new image and a new index.
version=$(sha256sum "$dockerfile" | cut -c1-12)
image="jnana-code-$tool:$version"

if [ "$cmd" = build ]; then
  docker image inspect "$image" >/dev/null 2>&1 && exit 0
  args=(-f "$dockerfile" -t "$image")
  # The session's proxy listens on the host's loopback and re-signs TLS. The CA is a build
  # secret, so it stays out of the image.
  if [ -n "${HTTPS_PROXY:-}" ]; then
    args+=(--network=host --build-arg HTTPS_PROXY)
  fi
  if [ -s /root/.ccr/ca-bundle.crt ]; then
    args+=(--secret id=ca,src=/root/.ccr/ca-bundle.crt)
  fi
  DOCKER_BUILDKIT=1 exec docker build "${args[@]}" "$here"
fi

tree=
if [ "${1:-}" = -C ]; then
  [ $# -ge 2 ] || die "$usage"
  tree=$2
  shift 2
fi
[ -n "$tree" ] || tree=$(git rev-parse --show-toplevel 2>/dev/null) || tree="$here/../.."
tree=$(cd "$tree" && pwd -P) || die "no such directory"
# Only a Jnana checkout is ever mounted: never a home folder or a whole disk by mistake.
[ -e "$tree/.git" ] && [ -f "$tree/Cargo.toml" ] && [ -d "$tree/crates/db" ] || die "not a Jnana worktree: $tree"
docker image inspect "$image" >/dev/null 2>&1 || die "$tool is not built yet: $here/run.sh $tool build"

# One index per tree and per image (and with or without vendored code).
index="jnana-code-$tool-$version-$(printf %s "$tree" | sha256sum | cut -c1-12)"
if [ "${CODE_TOOLS_VENDOR:-0}" = 1 ]; then index+=-vendor; fi

box=(--rm -i --init --network=none --read-only --cap-drop=ALL --security-opt=no-new-privileges
  --memory=2g --memory-swap=2g --cpus=2 --pids-limit=256 --tmpfs /tmp:size=256m -e HOME=/tmp
  -v "$tree:/repo:ro" -v "$index:/index")
# Left out: build output and the archived docs, hidden under empty mounts.
for hidden in target docs/archive; do
  if [ -d "$tree/$hidden" ] && [ ! -L "$tree/$hidden" ]; then box+=(--tmpfs "/repo/$hidden:ro"); fi
done

# Register the tree in this index once. Vendored code (crates/db/vendor) is left out by
# Code Atlas itself; CODE_TOOLS_VENDOR=1 puts it in.
# shellcheck disable=SC2016
setup='
  catl project show jnana >/dev/null 2>&1 || catl project create jnana --repo /repo=jnana >&2
  if [ "$VENDOR" = 1 ]; then include="--include ** --include crates/db/vendor/**"; else include=; fi
  set -f
  catl project set-repo jnana jnana --exclude docs/archive/** --exclude target/** $include >/dev/null
  set +f
  exec catl -p jnana "$@"'
# The reading tools only: atlas_edit, their one writing tool, is not listed and is refused.
reading=atlas_api,atlas_callees,atlas_callers,atlas_context,atlas_explain,atlas_impact,atlas_overview
reading+=,atlas_patterns,atlas_search,atlas_similar,atlas_status,atlas_symbol,atlas_tests_for,atlas_unused
case "$cmd" in
  serve) set -- mcp --tools "$reading" ;;
  index) set -- index "$@" ;;
  query)
    # Never the commands that edit, wire agents, watch, call a language server or an LLM.
    case "${1:-}" in
      search | symbol | callers | callees | impact | context | outline | find | hierarchy | explain | \
        read | tests-for | path | api | docs | query | status | refs) ;;
      *) die "atlas query takes: search symbol callers callees impact context outline find hierarchy explain read tests-for path api docs query status refs" ;;
    esac
    ;;
  *) die "$usage" ;;
esac
exec docker run "${box[@]}" -e VENDOR="${CODE_TOOLS_VENDOR:-0}" --entrypoint sh "$image" -c "$setup" sh "$@"
