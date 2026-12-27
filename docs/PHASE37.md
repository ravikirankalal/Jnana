# Phase 37: the left panels' icons

Board `panel-marks` (`crates/mocks/src/panel_marks.rs`). **Waits for the user.**

The user, 27 Dec 2026:

> "In the left database panel, the table icon should follow the color code, same color code that has been used for the table tabs, table tab icons. And the same should be followed for the files. In the left scripts panel, files should show their corresponding icons. And I feel icon sizes can be bigger to match the icon size in the tab bar."

## The rule

A coloured mark opens as a tab, and that tab has the same mark. Everything else is quiet.

| Line | Icon | Colour |
|---|---|---|
| Table, view, materialized view | as today | the table tab's |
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

## What does not move

The marks' column stays 15 px wide: the 14 px drawing fits in it. So the names in all left panels stay where they are, and so do line heights and indentation. The icons of Connections (databases, groups) take the same size, so that the panels agree; their colours stay. The Agent panel's lines don't use this column and don't change.

## Library

- New: `ObjectMark` (`crates/ui/src/system/marks/object_mark.rs`), the one place that says which icon and hue a line has. It is a `MarkColumn` with the tab bar's own `tab_kind_icon` in it.
- Not changed yet: `GroupRow`, which draws folders and connection groups. It takes `ObjectMark::folder` when this is built, so the app looks the same until then.

## To build, once approved

- `crates/explorer/src/lib.rs` (`render_row`), `crates/scripts/src/view/rows.rs` (`render_row`), `crates/explorer/src/connections.rs`, `GroupRow`, and the engine mark in the header over the panels (`header_ui.rs`), which stands in the same column.
- The same object elsewhere in these panels: the ghost of a dragged script (`moving.rs`), a table script's tooltip (`rows.rs`), Table details' title (`inspector.rs`; full strength, since it is what is shown).
- `docs/DESIGN.md`, `docs/HLD.html`.

## The same objects elsewhere, not part of this

- Already in the hues: the tabs, the tab list, a dragged tab.
- Quiet today: the palette (⌘K: tables, files, queries, tabs), Recently closed in the tab list, the New tab menu, the statements dialog.
