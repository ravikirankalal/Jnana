# Phase 37: the left panels' icons

Board `panel-marks` (`crates/mocks/src/panel_marks.rs`). **Approved 27 Dec 2026** with one change (the user: "mocks look good, but, views should be of different color."), which is in the board now: views and materialized views have a hue of their own, in the panels and in their tabs (`TabKind::View`).

The user, 27 Dec 2026:

> "In the left database panel, the table icon should follow the color code, same color code that has been used for the table tabs, table tab icons. And the same should be followed for the files. In the left scripts panel, files should show their corresponding icons. And I feel icon sizes can be bigger to match the icon size in the tab bar."

## The rule

A coloured mark opens as a tab, and that tab has the same mark. Everything else is quiet.

| Line | Icon | Colour |
|---|---|---|
| Table | as today | the table tab's olive |
| View, materialized view | as today, each its own drawing | the views' own light cyan, on their tabs too |
| `.sql` file | the file tab's (today: a query's) | the file tab's |
| A table tab's script | table (its header doesn't say when it is a view) | the table tab's |
| Folder, schema | as today | quiet |
| A table the connection doesn't have | as today | quiet |
| A query under a script | none, as today: it is a place in the file | |
| "Couldn’t read this folder" | as today | danger |
| Section headings (Favorites, Frequently opened, schemas) | the fold arrow, as today | quiet |

- **Strength.** At rest the hue of a tab behind the front one, so a list of 200 tables stays calm; on the selected line the front tab's. Contrast is at least 3.2:1 on every ground in both themes. The panels and the title bar have the same ground, so the colours match exactly.
- **Open in a tab** is still said by the dot at the right, not by the icon.
- **Size.** The tab bar's: drawings reach 14 px, about 11 today.

## The views' hue

`Accent::TabView`: dark `#78DDFB`, light `#014867`; `TabKind::View` for views and materialized views (`TabKind::for_object` says which).

- **Why not teal:** done's green is a teal in both themes, so a teal view would read as a state. Light cyan lies between it and the selection's blue, at least 25° of hue from both and from every other kind (a theme test checks it).
- **Distances** (OKLab × 100). Beside it in the tab bar and panels the nearest colour is done's green in the dark theme (12.2) and the quiet grey in the light one (8.3); the table's olive is 17 and 16 away.
- **Nearest of all** are two column types: programs' cyan in the dark theme (7.0), numbers' sky in the light one (5.7). They stand inside a schema page, on other glyphs.
- **Contrast:** a tab behind the front one, on a selected line: 5.6:1 dark, 4.2:1 light; everywhere else more.
- A view's schema tab keeps the schema tabs' hue: there the hue says what the page is.

## What does not move

The marks' column stays 15 px wide: the 14 px drawing fits in it. So the names in all left panels stay where they are, and so do line heights and indentation. The icons of Connections (databases, groups) take the same size, so that the panels agree; their colours stay. The Agent panel's lines don't use this column and don't change.

## Library

- New: `ObjectMark` (`crates/ui/src/system/marks/object_mark.rs`), the one place that says which icon and hue a line has. It is a `MarkColumn` with the tab bar's own `tab_kind_icon` in it.
- Not changed yet: `GroupRow`, which draws folders and connection groups. It takes `ObjectMark::folder` when this is built, so the app looks the same until then.

## To build, once approved

- `crates/explorer/src/lib.rs` (`render_row`), `crates/scripts/src/view/rows.rs` (`render_row`), `crates/explorer/src/connections.rs`, `GroupRow`, and the engine mark in the header over the panels (`header_ui.rs`), which stands in the same column.
- The same object elsewhere in these panels: the ghost of a dragged script (`moving.rs`), a table script's tooltip (`rows.rs`), Table details' title (`inspector.rs`; full strength, since it is what is shown).
- `docs/DESIGN.md`, `docs/HLD.html`.

## The palette and Recently closed

**Built, with the user's yes of 27 Dec 2026** to "Should the same colours also go into the palette (⌘K) and Recently closed?" The same rule holds there: a coloured icon opens as a tab, and that tab has the same icon, hue and size.

- **Palette:** tables, views and materialized views, `.sql` files, scratch files (ink, as their tab) and open query and table tabs, with the front strength on the selected row and on the preview's title. Commands, connections, recent statements and other rows stay quiet. Names don't move and rows keep their height. (Terminals and schema tabs are not rows of the palette.)
- **Recently closed:** the icon and hue of what comes back; a closed table tab on a view as a view where the catalog as last read knows it, else a table's. Its rows are drawn as the open tabs' above them, so the icons have one size and the names one line, and the last one draws its own ⌘⇧T.

## The same objects elsewhere, not part of this

- Already in the hues: the tabs, the tab list, a dragged tab.
- Quiet: the New tab menu (commands, and the menu draws its icons smaller than a tab's) and the statements dialog (its badge runs a statement in the same tab; it opens none).
