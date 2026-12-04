#!/usr/bin/env bash
# Assemble the product page into _site/ (or the directory given), copying the
# screenshots, brand files and fonts it uses from where they live in the repo.
# Nothing is moved or duplicated in git. The Pages workflow runs this script;
# run it locally and open _site/index.html (or serve it: python3 -m http.server -d _site).
#
#   site/build.sh [out-dir]
set -euo pipefail
cd "$(dirname "$0")/.."
OUT=${1:-_site}

rm -rf "$OUT"
mkdir -p "$OUT/screenshots" "$OUT/brand" "$OUT/fonts"

cp site/index.html site/styles.css "$OUT/"

for shot in hero-light hero-dark review-edits-light review-edits-dark activity-light activity-dark \
            sessions-per-tab-light sessions-per-tab-dark explain-analyze-light mariadb-result-light \
            oracle-result-light palette-light palette-dark; do
  cp "docs/screenshots/showcase/$shot.png" "$OUT/screenshots/"
done

cp brand/logo/jnana-lockup-horizontal.svg brand/logo/jnana-lockup-horizontal-dark.svg \
   brand/logo/jnana-mark.svg brand/logo/jnana-mark-dark.svg \
   brand/web/favicon.svg brand/web/favicon.ico brand/web/apple-touch-icon.png \
   brand/web/icon-192.png brand/web/icon-512.png brand/web/site.webmanifest \
   "$OUT/brand/"
cp brand/applications/social-preview-dark.png "$OUT/brand/"

cp crates/ui/assets/fonts/Inter-Regular.ttf crates/ui/assets/fonts/Inter-SemiBold.ttf \
   crates/ui/assets/fonts/Inter-Bold.ttf crates/ui/assets/fonts/JetBrainsMono-Regular.ttf \
   crates/ui/assets/fonts/Inter-LICENSE.txt crates/ui/assets/fonts/JetBrainsMono-OFL.txt \
   "$OUT/fonts/"

# GitHub Pages: serve files as they are (no Jekyll processing).
touch "$OUT/.nojekyll"
echo "site: built $OUT ($(du -sh "$OUT" | cut -f1))"
