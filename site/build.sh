#!/usr/bin/env bash
# Assemble the product page into _site/ (or the directory given), copying the
# brand files and font licences it uses from where they live in the repo.
# Nothing is moved or duplicated in git. The Pages workflow runs this script;
# run it locally and serve it: python3 -m http.server -d _site.
#
#   site/build.sh [out-dir]
#
# Three things are filled in here, so that the pages stay plain HTML:
# - site/site.env: the newest release, its sizes and the donation link
#   ({{NAME}} in a page; <!-- if donate --> and <!-- if no donate -->);
# - site/sponsors.txt: who is thanked (<!-- sponsors -->), nothing while empty;
# - site/windows/<slot>-light.png and <slot>-dark.png: real windows of the app.
#   A slot with both files shows them; until then it keeps its drawing. The
#   slots, their sizes and their words are in index.html (<!-- slot:… -->).
set -euo pipefail
cd "$(dirname "$0")/.."
OUT=${1:-_site}
# shellcheck source=site/site.env
. site/site.env

rm -rf "$OUT"
mkdir -p "$OUT/brand" "$OUT/fonts"

READY=""
for light in site/windows/*-light.png; do
  [ -f "$light" ] || continue
  slot=$(basename "$light" -light.png)
  if [ -f "site/windows/$slot-dark.png" ]; then
    mkdir -p "$OUT/windows"
    cp "$light" "site/windows/$slot-dark.png" "$OUT/windows/"
    READY="$READY $slot "
  else
    echo "site: $slot has no dark window yet, so its drawing stays" >&2
  fi
done
if [ -d site/sponsors ]; then cp -R site/sponsors "$OUT/sponsors"; fi

# Fills one page in.
page() {
  RELEASE="$RELEASE" DOWNLOAD_SIZE="$DOWNLOAD_SIZE" INSTALLED_SIZE="$INSTALLED_SIZE" \
  DOWNLOAD_URL="$DOWNLOAD_URL" DONATE_URL="$DONATE_URL" READY="$READY" awk '
    function html(text) { gsub(/&/, "\\&amp;", text); gsub(/"/, "\\&quot;", text); gsub(/</, "\\&lt;", text); return text }
    function trim(text) { gsub(/^[ \t]+|[ \t]+$/, "", text); return text }
    function fill(line, name,   mark, at) {
      mark = "{{" name "}}"
      while ((at = index(line, mark)) > 0) line = substr(line, 1, at - 1) html(ENVIRON[name]) substr(line, at + length(mark))
      return line
    }
    function sponsors(   line, part, n, shown, many) {
      while ((getline line < "site/sponsors.txt") > 0) {
        if (line ~ /^[ \t]*(#|$)/) continue
        n = split(line, part, "|")
        shown = html(trim(part[1]))
        if (n > 2 && trim(part[3]) != "") shown = "<img src=\"sponsors/" html(trim(part[3])) "\" alt=\"" shown "\" height=\"40\" loading=\"lazy\">"
        if (n > 1 && trim(part[2]) != "") shown = "<a href=\"" html(trim(part[2])) "\" rel=\"sponsored noopener\">" shown "</a>"
        if (!many++) print "    <div class=\"sponsors\">\n      <h2>Sponsors</h2>\n      <p>Thank you to those who pay for work on Jnana.</p>\n      <ul>"
        print "        <li>" shown "</li>"
      }
      close("site/sponsors.txt")
      if (many) print "      </ul>\n    </div>"
    }
    /<!-- if donate -->/      { hide = (ENVIRON["DONATE_URL"] == ""); next }
    /<!-- if no donate -->/   { hide = (ENVIRON["DONATE_URL"] != ""); next }
    /<!-- end if -->/         { hide = 0; next }
    /<!-- sponsors -->/       { sponsors(); next }
    /<!-- end slot -->/       { drawn = 0; next }
    /<!-- slot:/ {
      # <!-- slot:NAME WIDTHxHEIGHT the words for who cannot see it -->
      line = $0
      sub(/^.*<!-- slot:/, "", line); sub(/ *-->.*$/, "", line)
      name = line; sub(/ .*$/, "", name)
      rest = substr(line, length(name) + 2)
      size = rest; sub(/ .*$/, "", size)
      words = substr(rest, length(size) + 2)
      split(size, box, "x")
      if (index(ENVIRON["READY"], " " name " ")) {
        print "<picture><source media=\"(prefers-color-scheme: dark)\" srcset=\"windows/" name "-dark.png\"><img class=\"window\" src=\"windows/" name "-light.png\" width=\"" box[1] "\" height=\"" box[2] "\" alt=\"" html(words) "\"" (name == "hero" ? "" : " loading=\"lazy\"") "></picture>"
        drawn = 1
      }
      next
    }
    hide || drawn { next }
    {
      line = $0
      n = split("RELEASE DOWNLOAD_SIZE INSTALLED_SIZE DOWNLOAD_URL DONATE_URL", names, " ")
      for (i = 1; i <= n; i++) line = fill(line, names[i])
      print line
    }
  ' "site/$1" > "$OUT/$1"
}
page index.html
page download.html

cp site/styles.css site/page.js site/sitemap.xml site/site.webmanifest "$OUT/"
# Google Search Console checks this file again from time to time: keep it.
cp site/googleca023bd6a2515819.html "$OUT/"

cp brand/logo/jnana-lockup-horizontal.svg brand/logo/jnana-lockup-horizontal-dark.svg "$OUT/brand/"
# The app's icon: in a browser's tab the tile of the system's mode (the .ico, for
# a browser that takes no SVG, is the light one); for a phone's home screen the
# light one filling its square, since the phone rounds it itself.
for icon in favicon.svg favicon.ico apple-touch-icon.png icon-192.png icon-512.png; do cp "brand/web/$icon" "$OUT/brand/"; done
# What a shared link shows: the dark one holds on a light page and a dark one.
cp brand/applications/social-preview-dark.png "$OUT/brand/social-preview.png"

# The app's own fonts, cut to the letters a page needs, with their licences.
cp site/fonts/*.woff2 "$OUT/fonts/"
cp crates/ui/assets/fonts/Inter-LICENSE.txt crates/ui/assets/fonts/JetBrainsMono-OFL.txt "$OUT/fonts/"

# GitHub Pages: serve files as they are (no Jekyll processing).
touch "$OUT/.nojekyll"
echo "site: built $OUT ($(du -sh "$OUT" | cut -f1))"
