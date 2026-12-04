# Jnana brand

Work in progress on the `brand/identity` branch. The mark is approved; the rest
of the kit (wordmark and lockups, app icons, palette, typography, voice, usage
rules, applications) follows.

## The mark: the found-row stack

Three rows of a table stacked into a cube, the way a database stores them. The
middle row stops at half its length, and the part your query found is lit.

- Geometry: exact 30° isometric cube, three equal rows, the found part is half
  a row. Every seam is a real gap of the same width (no strokes, masks or
  text), so the mark sits on any background.
- Colour: ink `#1E222B` and lapis `#2D56C8` on light; `#E4E2DC` and
  `#7D9BF0` on dark (the app's own tokens).
- Source of truth: `source/mark.py` generates every SVG in `logo/`. Change the
  geometry there, then run `python3 brand/source/mark.py`.

| File | Use |
|---|---|
| `logo/jnana-mark.svg` | Primary, on light backgrounds |
| `logo/jnana-mark-dark.svg` | Primary, on dark backgrounds |
| `logo/jnana-mark-mono.svg` | One colour (`currentColor`): in-app glyph, docs |
| `logo/jnana-mark-black.svg`, `-white.svg` | One colour for print and photos |
| `logo/jnana-mark-small.svg`, `-small-dark.svg` | 16–32 px cut with wider seams: favicon, tabs |
| `logo/png/` | PNG exports (512 and 1024; the small cut at 16, 32, 64) |

Clearance for trademark use has not been checked; do a professional search
before registering the mark.
