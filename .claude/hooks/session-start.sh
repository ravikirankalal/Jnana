#!/bin/bash
# Cloud sessions stop every process when they go idle; start the local test
# databases again on each session start or resume.
set -euo pipefail

if [ "${CLAUDE_CODE_REMOTE:-}" != "true" ]; then
  exit 0
fi

cd "${CLAUDE_PROJECT_DIR:-.}"
dev/start-dbs.sh
