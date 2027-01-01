# Jnana brand

The visual guide is [`guide.html`](guide.html) (open it in a browser; it shows every asset in light and dark).
This file is the short version for GitHub.

<picture><source media="(prefers-color-scheme: dark)" srcset="logo/png/jnana-lockup-horizontal-dark.png"><img alt="Jnana lockup" src="logo/png/jnana-lockup-horizontal.png" width="420"></picture>

## A cube of data, a selected column, a J

- **A table, as a solid.** Three whole faces read at once as a cube: one block of data.
- **Columns.** The left face is split at its middle: a table seen side on, two columns.
- **The column you selected.** The right column is emerald: what your query picked out, the way `SELECT` picks columns.
- **J for Jnana.** Read the emerald as one shape: the right face is the stem, the selected column the hook.

Isometric cube at exact 30°. Seams are real gaps, 6/208 of the height, on every face edge and the split, never
strokes. Emerald is the only colour. One drawing at every size; `source/build.py` generates every file.
On the app icon the hexagon is 600 tall on Apple's 824 tile body, centred, its corners on a 300 px circle
(construction on the canvas "Jnana icon, simplified").

## Loading animation

The selected column circles the cube: the emerald travels round the cube's sides, across the front corner and
out behind, then comes back round; the top never changes. One turn per 2 s, constant speed; every loop passes through the static mark.
Use it for app-level waits (startup, a session's first connection) at 32–96 px with a text label; inline
waits keep the kit's Spinner. Reduced motion shows the static mark. Full spec: `docs/DESIGN.md`.

<picture><source media="(prefers-color-scheme: dark)" srcset="motion/jnana-loading-dark.svg"><img alt="Loading animation" src="motion/jnana-loading-light.svg" width="128"></picture>

Files: `motion/jnana-loading.svg` (follows the theme), `-light` / `-dark` as SVG, animated PNG and GIF.

## Colour

| Colour | Light | Dark | Role |
|---|---|---|---|
| Paper | `#F7F7F4` | `#191917` | Background, main surface |
| Ink | `#1E222B` | `#E4E2DC` | Text, the mark's cube |
| Emerald | `#009E4F` | `#009E4F` | Brand accent: the selected column, primary actions |
| Emerald, lines | `#008342` | `#009E4F` | The accent as a line or icon: focus ring, borders, underlines |
| Emerald, text | `#006B35` | `#00B85C` | The accent as text: links, labels |
| Wash | `#ECECE7` | `#252523` | Secondary surfaces: sidebar, gutters |
| Muted ink | `#5B616C` | `#A0A09E` | Secondary text, captions |
| Rule | `#DADAD2` | `#30302E` | Borders and dividers |
| Verdigris | `#1B655D` | `#6AC8BB` | Success |
| Ochre | `#8F5A0D` | `#E0AE5C` | Numbers, warning, open transaction |
| Madder | `#B3362F` | `#F07C72` | Danger, errors |

On emerald, use `#0B0B0C` (light) and `#0B0B0C` (dark).

| Contrast (WCAG 2) | Light | Dark |
|---|---|---|
| Ink on Paper | 14.83 | 13.59 |
| Muted ink on Paper | 5.80 | 6.72 |
| Emerald on Paper | 3.26 | 5.03 |
| Emerald, lines on Paper | 4.52 | 5.03 |
| Emerald, text on Paper | 6.20 | 6.72 |
| Verdigris on Paper | 6.38 | 8.88 |
| Ochre on Paper | 5.38 | 8.70 |
| Madder on Paper | 5.61 | 6.57 |
| Emerald on App background | 2.98 | 5.03 |
| Emerald, lines on App background | 4.13 | 5.03 |
| Emerald, text on App background | 5.67 | 6.72 |
| On emerald on Emerald | 5.62 | 5.62 |
| Ink on Wash | 13.43 | 11.85 |

Text needs 4.5:1; large text and icons 3:1. Emerald `#009E4F` is a fill; on light ground use `#008342` for lines and icons and `#006B35` for text. "App background" is the app's window colour (`#EDEDE8` light, `#191917` dark).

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

- Clear space: x on every side, 0.15 of the cube's height.
- Minimum size: mark 16 px (24 px where the two columns must read), 6 mm in print; lockup 96 px wide, 25 mm in print.
- Light files on light backgrounds, `-dark` files on dark ones.
- Don't stretch, rotate, recolour the selected column, move the split or the seams, or add shadows and outlines.

## README header

```html
<picture>
  <source media="(prefers-color-scheme: dark)" srcset="brand/applications/readme-header-dark.png">
  <img alt="Jnana: SQL client for you and your agents." src="brand/applications/readme-header-light.png" width="100%">
</picture>
```

## Files

| Need | File |
|---|---|
| Mark | `logo/jnana-mark.svg`, `logo/jnana-mark-dark.svg`, `-mono` (currentColor), `-black`, `-white` |
| Lockups | `logo/jnana-lockup-horizontal(-dark).svg`, `logo/jnana-lockup-stacked(-dark).svg`, `logo/jnana-wordmark(-dark).svg` |
| App icons | `icons/macos/Jnana.icns`, `Jnana-dark.icns` · `icons/windows/jnana.ico`, `jnana-light.ico` · `icons/linux/hicolor/` |
| Icon tiles | `icons/variants/{light,dark}/`, one per mode: SVG, PNG 16 to 1024, ICNS. light: tile `#F7F7F4`, cube `#1E222B`, selected column `#009E4F`; dark: tile `#17191E`, cube `#E4E2DC`, selected column `#009E4F`. Where one picture serves both modes it is the light one (`ONE_TILE` in `source/build.py`); on Windows and Linux it has a border. |
| macOS app icon, macOS 26 and later | `icons/macos/Jnana.icon`, an Icon Composer document (`source/build.py`, `mac_icon_composer`): the flat cube and the selected column as two planes over a full-square fill; macOS adds the mask, glass edges and shadow. The light tile's colours by default, the dark tile's in dark mode. Clear and tinted: selected column white, cube grey. |
| macOS app icon, older macOS | `icons/macos/Jnana.icns` (`mac_icon_a`): the light tile, the hexagon 600 tall on the 824 body and centred, the Dock's soft shadow, transparent around the tile. These systems can't switch an app's icon by mode, so it is the light one in both; `Jnana-dark.icns` is the dark tile, which no package uses. |
| Web | `web/favicon.svg` (the tile of the system's mode); in the light tile's colours `favicon.ico`, `apple-touch-icon.png`, `icon-192/512.png`; `site.webmanifest`, `head.html`. |
| Applications | `applications/`: README header, social preview, About, first run, splash |
| Loading animation | `motion/jnana-loading.svg` (follows theme), `-light` / `-dark` as SVG, animated PNG, GIF |
| Tokens | `palette/palette.json` |

Rebuild with `python3 brand/source/build.py` (needs `fonttools`, `Pillow`, Node and Playwright).

Trademark clearance has not been checked; do a professional search before registering the mark.
