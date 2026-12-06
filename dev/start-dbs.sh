#!/bin/bash
# Starts the local test databases (CLAUDE.md "Local test DBs") if they are not
# already running: Postgres, MariaDB, and Oracle Free in the docker container
# `oracle`. Safe to run any number of times; a missing service is skipped.
# Oracle takes a minute or two to accept connections after its container starts;
# this script does not wait for that.
set -uo pipefail

log() { echo "start-dbs: $*" >&2; }

# Off switch for no-database testing: while .build/dbs-off exists, start nothing
# (the session-start hook runs this for every agent session, including resumed ones).
if [ -e "$(dirname "$0")/../.build/dbs-off" ]; then log "skipped: .build/dbs-off is set"; exit 0; fi

if command -v pg_isready >/dev/null && ! pg_isready -h localhost -q 2>/dev/null; then
  service postgresql start >/dev/null 2>&1 && log "postgres started" || log "postgres failed to start"
fi

if command -v mysqladmin >/dev/null && ! mysqladmin ping --silent >/dev/null 2>&1; then
  service mariadb start >/dev/null 2>&1 && log "mariadb started" || log "mariadb failed to start"
fi

if command -v docker >/dev/null; then
  if ! docker info >/dev/null 2>&1 && command -v dockerd >/dev/null; then
    nohup dockerd >/tmp/dockerd.log 2>&1 &
    for _ in $(seq 1 30); do docker info >/dev/null 2>&1 && break; sleep 1; done
  fi
  if docker info >/dev/null 2>&1 && docker container inspect oracle >/dev/null 2>&1; then
    if [ "$(docker inspect -f '{{.State.Running}}' oracle)" != true ]; then
      docker start oracle >/dev/null && log "oracle container started (ready in 1-2 min)"
    fi
  fi
fi
exit 0
