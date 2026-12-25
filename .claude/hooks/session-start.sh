#!/bin/bash
# Cloud sessions stop every process when they go idle; start the local test
# databases again on each session start or resume.
set -euo pipefail

if [ "${CLAUDE_CODE_REMOTE:-}" != "true" ]; then
  exit 0
fi

cd "${CLAUDE_PROJECT_DIR:-.}"
dev/start-dbs.sh

# Build the Code Atlas image (dev/code-tools) in the background, one build at a time, and only
# where it is missing: about 6 minutes in a new session, nothing after that. Nothing here is waited
# for, and a failure only shows in the log. It needs about 4 GB: with less than 15 GB free, Jnana's
# own builds come first and it is skipped.
nohup flock -n /tmp/jnana-code-tools.lock sh -c '
  free=$(df -Pk / | awk "NR==2 {print \$4}")
  if [ "$free" -lt 15000000 ]; then echo "skipped: less than 15 GB free"; exit 0; fi
  dev/code-tools/run.sh atlas build && dev/code-tools/run.sh atlas index
' </dev/null >/tmp/jnana-code-tools.log 2>&1 &
