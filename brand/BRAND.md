# Jnana brand

The visual guide is [`guide.html`](guide.html) (open it in a browser; it shows every asset in light and dark).
This file is the short version for GitHub.

<picture><source media="(prefers-color-scheme: dark)" srcset="logo/png/jnana-lockup-horizontal-dark.png"><img alt="Jnana lockup" src="logo/png/jnana-lockup-horizontal.png" width="420"></picture>

## The mark is a found row

Three rows of a table, stacked into a cube the way a database stores them. The middle row stops at half its
length, and the part your query found is lit in lapis.

- Isometric cube at exact 30°, three equal rows: each 0.30 of the cube's height, gaps 0.05.
- Seams are real gaps, 6/208 of the height, never strokes. The found part is the only colour.
- One drawing at every size. `source/build.py` generates every file; don't redraw it.

## Loading animation

The found part circles the cube: the lit part travels along the middle row, across the front corner and out
behind, then comes back round. One turn per 2 s, constant speed; every loop passes through the static mark.
Use it for app-level waits (startup, a session's first connection) at 32–96 px with a text label; inline
waits keep the kit's Spinner. Reduced motion shows the static mark. Full spec: `docs/DESIGN.md`.

<picture><source media="(prefers-color-scheme: dark)" srcset="motion/jnana-loading-dark.svg"><img alt="Loading animation" src="motion/jnana-loading-light.svg" width="128"></picture>

Files: `motion/jnana-loading.svg` (follows the theme), `-light` / `-dark` as SVG, animated PNG and GIF.

## Colour

| Colour | Light | Dark | Role |
|---|---|---|---|
| Paper | `#F7F7F4` | `#17191E` | Background, main surface |
| Ink | `#1E222B` | `#E4E2DC` | Text, the mark's rows |
| Lapis | `#2D56C8` | `#7D9BF0` | Brand accent, the found part, primary actions, focus |
| Wash | `#ECECE7` | `#21242B` | Secondary surfaces: sidebar, gutters |
| Muted ink | `#5B616C` | `#9AA0AB` | Secondary text, captions |
| Rule | `#DADAD2` | `#2C3039` | Borders and dividers |
| Verdigris | `#2E8070` | `#6CC3A9` | Strings, success |
| Ochre | `#8F5A0D` | `#E0AE5C` | Numbers, warning, open transaction |
| Madder | `#B3362F` | `#F07C72` | Danger, errors |

On lapis, use `#FFFFFF` (light) and `#10131A` (dark).

| Contrast (WCAG 2) | Light | Dark |
|---|---|---|
| Ink on Paper | 14.83 | 13.57 |
| Muted ink on Paper | 5.80 | 6.69 |
| Lapis on Paper | 5.97 | 6.55 |
| Verdigris on Paper | 4.41 | 8.39 |
| Ochre on Paper | 5.38 | 8.69 |
| Madder on Paper | 5.61 | 6.56 |
| On lapis on Lapis | 6.41 | 6.92 |
| Ink on Wash | 13.43 | 11.99 |

Text needs 4.5:1; large text and icons 3:1. Light verdigris `#2E8070` is 4.41:1 on paper: use it for icons and large text, and `#2E7A6B` (4.76:1, the app's string colour) for small text.

## Type

- **Inter** SemiBold for headings and the wordmark (outlined, -2% tracking), Inter Regular for text.
- **JetBrains Mono** for SQL, values, timings and versions.
- Both are SIL Open Font License and already embedded in the app.
- README and docs: `##` headings in sentence case, no emoji; the header image below.

## Voice

Say what happened. Specific, plain, honest, calm.

| Write | Not |
|---|---|
| Your last statement did not run. | Oops! Something went wrong. |
| Stopped at 10,000 rows. The server was told to cancel the rest. | Results truncated for performance. |
| Commit 3 changes to shop (Production)? | Are you sure? |
| Outcome unknown: the connection closed before the server replied. | Connection error. Please try again. |

No hype words: blazing, seamless, magic, simply, just.

## Usage

- Clear space: one row height (x) on every side.
- Minimum size: mark 16 px (24 px where the stripes must read), 6 mm in print; lockup 96 px wide, 25 mm in print.
- Light files on light backgrounds, `-dark` files on dark ones.
- Don't stretch, rotate, recolour the found part, change the stripes or seams, or add shadows and outlines.

## README header

```html
<picture>
  <source media="(prefers-color-scheme: dark)" srcset="brand/applications/readme-header-dark.png">
  <img alt="Jnana: a fast, native SQL client that shows you everything it does." src="brand/applications/readme-header-light.png" width="100%">
</picture>
```

## Files

| Need | File |
|---|---|
| Mark | `logo/jnana-mark.svg`, `logo/jnana-mark-dark.svg`, `-mono` (currentColor), `-black`, `-white` |
| Lockups | `logo/jnana-lockup-horizontal(-dark).svg`, `logo/jnana-lockup-stacked(-dark).svg`, `logo/jnana-wordmark(-dark).svg` |
| App icons | `icons/macos/Jnana.icns`, `Jnana-dark.icns` · `icons/windows/jnana.ico`, `jnana-light.ico` · `icons/linux/hicolor/` |
| macOS app icon, macOS 26 and later | `icons/macos/Jnana.icon`, an Icon Composer document (`source/build.py`, `mac_icon_composer`): flat rows and found part as two planes over a full-square fill; macOS adds the mask, glass edges and shadow. Light: paper `#F7F7F4`, ink `#1E222B`, lapis `#2D56C8`. Dark: tile `#1E222B`, rows `#EFEDE7`, found part `#8EA9F5`. Clear and tinted: found part white, rows grey. |
| macOS app icon, older macOS | `icons/macos/Jnana.icns` (phase 21, direction A, `mac_icon_a`): the ink tile with the dark colours above, the glyph at 64 % of the tile, the Dock's soft shadow, transparent around the tile. `Jnana-dark.icns` is the same icon, kept for the file name. |
| Web | `web/favicon.svg` (follows theme), `favicon.ico`, `apple-touch-icon.png`, `icon-192/512.png`, `site.webmanifest`, `head.html` |
| Applications | `applications/`: README header, social preview (use the dark one on GitHub), About, first run, splash |
| Loading animation | `motion/jnana-loading.svg` (follows theme), `-light` / `-dark` as SVG, animated PNG, GIF |
| Tokens | `palette/palette.json` |

Rebuild everything with `python3 brand/source/build.py` (needs `fonttools`, `Pillow`, Node and Playwright).

Trademark clearance has not been checked; do a professional search before registering the mark.
