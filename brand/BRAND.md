# Jnana brand

The visual guide is [`guide.html`](guide.html) (open it in a browser; it shows every asset in light and dark).
This file is the short version for GitHub.

<picture><source media="(prefers-color-scheme: dark)" srcset="logo/png/jnana-lockup-horizontal-dark.png"><img alt="Jnana lockup" src="logo/png/jnana-lockup-horizontal.png" width="420"></picture>

## The mark is a found row

Three rows of a table, stacked into a cube the way a database stores them. The middle row stops at half its
length, and the part your query found is lit in emerald.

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
| Emerald | `#009E4F` | `#009E4F` | Brand accent: the found part, primary actions |
| Emerald, lines | `#008342` | `#009E4F` | The accent as a line or icon: focus ring, borders, underlines |
| Emerald, text | `#006B35` | `#00B85C` | The accent as text: links, labels |
| Wash | `#ECECE7` | `#21242B` | Secondary surfaces: sidebar, gutters |
| Muted ink | `#5B616C` | `#9AA0AB` | Secondary text, captions |
| Rule | `#DADAD2` | `#2C3039` | Borders and dividers |
| Verdigris | `#1B655D` | `#6AC8BB` | Success |
| Ochre | `#8F5A0D` | `#E0AE5C` | Numbers, warning, open transaction |
| Madder | `#B3362F` | `#F07C72` | Danger, errors |

On emerald, use `#0B0B0C` (light) and `#0B0B0C` (dark).

| Contrast (WCAG 2) | Light | Dark |
|---|---|---|
| Ink on Paper | 14.83 | 13.57 |
| Muted ink on Paper | 5.80 | 6.69 |
| Emerald on Paper | 3.26 | 5.03 |
| Emerald, lines on Paper | 4.52 | 5.03 |
| Emerald, text on Paper | 6.20 | 6.71 |
| Verdigris on Paper | 6.38 | 8.87 |
| Ochre on Paper | 5.38 | 8.69 |
| Madder on Paper | 5.61 | 6.56 |
| Emerald on App background | 2.98 | 5.03 |
| Emerald, lines on App background | 4.13 | 5.03 |
| Emerald, text on App background | 5.67 | 6.71 |
| On emerald on Emerald | 5.62 | 5.62 |
| Ink on Wash | 13.43 | 11.99 |

Text needs 4.5:1; large text and icons 3:1. Emerald `#009E4F` is a fill; on light ground use `#008342` for lines and icons and `#006B35` for text. "App background" is the app's window colour (`#EDEDE8` light, `#17191E` dark).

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
| Icon tiles | `icons/variants/{green,light,dark}/`: SVG, PNG 16 to 1024, ICNS. green: tile `#009E4F`, cube `#FFFFFF`, found part `#0B0B0C`; light: tile `#F7F7F4`, cube `#1E222B`, found part `#009E4F`; dark: tile `#17191E`, cube `#E4E2DC`, found part `#009E4F`. `MAIN_TILE` in `source/build.py` picks the app icon: green for now, not yet picked by the user over the other two. |
| macOS app icon, macOS 26 and later | `icons/macos/Jnana.icon`, an Icon Composer document (`source/build.py`, `mac_icon_composer`): flat rows and found part as two planes over a full-square fill; macOS adds the mask, glass edges and shadow. The same in light and dark: tile `#009E4F`, rows `#FFFFFF`, found part `#0B0B0C`. Clear and tinted: found part white, rows grey. |
| macOS app icon, older macOS | `icons/macos/Jnana.icns` (the geometry of phase 21, direction A, `mac_icon_a`): the green tile with the colours above, the glyph at 64 % of the tile, the Dock's soft shadow, transparent around the tile. `Jnana-dark.icns` is the same icon, kept for the file name. |
| Web | `web/favicon.svg` (follows theme), `favicon.ico`, `apple-touch-icon.png`, `icon-192/512.png`, `site.webmanifest`, `head.html`. Not rebuilt: still the colours from before emerald. |
| Applications | `applications/`: README header and social preview (not rebuilt: still the colours from before emerald), About, first run, splash |
| Loading animation | `motion/jnana-loading.svg` (follows theme), `-light` / `-dark` as SVG, animated PNG, GIF |
| Tokens | `palette/palette.json` |

Rebuild with `python3 brand/source/build.py` (needs `fonttools`, `Pillow`, Node and Playwright).

Trademark clearance has not been checked; do a professional search before registering the mark.
