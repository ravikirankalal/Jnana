#!/usr/bin/env bash
# Regenerates the full rustdoc HTML for gpui + gpui-kit locally (not committed: ~100MB).
# Output: target/doc/gpui/index.html and target/doc/gpui_kit/index.html
set -euo pipefail
cd "$(dirname "$0")/.."
cargo doc --no-deps -p gpui-pre -p gpui-kit -p gpui-component "$@"
echo "Open target/doc/gpui/index.html"
