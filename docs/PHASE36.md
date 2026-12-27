# Phase 36: the table tab's bars

Board `table-result-bar` (`crates/mocks/src/table_result_bar.rs`). **Approved 27 Dec 2026** (the user: "Looks right").

**Built** in the table tab: the commands on the result's tabs (`QueryTab::result_commands`, one builder that a query tab can use too) and the line under the rows.

The user then said yes to both open questions. **Built:** one fixed-size bar button everywhere (the list below), so no label slides out anywhere. A query tab's commands move up too ([next section](#the-query-tab), **approved 27 Dec 2026**: "approved, build it for the query tabs"; built).

The user, 27 Dec 2026:

> "In the primary table tab, when the results are being shown, many of the icons and buttons that could be on the result tab bar are still in the topmost bar. Don't need to move all the icons and buttons, but some of them need to move to the result tab bar."
>
> "Also remove in place text expansion for all these buttons."
>
> "Also, in the same place where the raw query is being shown, down button need not be shown when the query is only one line."

## The query tab

On the same board, its first seven states. In ⋯ under 20 rem there is also "Copy as…", so no format is out of reach. Edit, Raw, Copy, ▾ and Export… move from the line under the result to the right end of its tab bar, as icons, in the table tab's order.

**The bar, from the left:** Activity, the results, room, the result's commands, a hairline, the panel's buttons (⋯, size, fold). The panel's buttons are last and always there, so they never move; the hairline is there only with commands. They get the commands' size (24 px, 20 today).

**Whose commands:** the tab's in front, as in a table tab.

| In front | Commands |
|---|---|
| A result of the last run | Edit, Raw, Copy, Export |
| Rows opened from Activity | Raw, Copy, Export; Run again stays on the line under them |
| Activity, Plan | none |
| A write without rows | none: it has no tab, Activity says what it did (there is no Messages tab since phase 29) |
| While another statement runs | those of the rows in front (today they vanish while anything runs) |
| The panel folded | none: no rows are in sight. ⌘⇧C still copies |

**Narrow.** First the tabs scroll and are counted. Under 30 rem (450 px) Raw and Export go into ⋯, above "Dock panel"; under 20 rem (300 px) Edit and Copy too. The panel's usual width at the right (32.5 rem) shows all four. Today a panel docked at the right has no Export at all.

**Left on the line under the result:** row count, time, loading more, the row limit's note; at its right end find, what runs, "Failed", "Copied 4 rows as CSV".

**Not affected:** a result block in the Terminal or in Activity, and the Raw view's own bar.

Built: `result_line` keeps find, the status and what was copied; `render_output_bar` puts the commands before the panel's controls and reads the bar's own width; `front_rows` says whose they are, for both kinds of tab.

## What moves, what stays

| | Today | Proposed |
|---|---|---|
| Edit, Raw, Copy, Copy as ▾, Export… | path row | right end of the result's tab bar, same order |
| Run time | path row | the line under the rows: "First 500 rows · 12 ms" |
| Find (⌘F) | path row | the line under the rows, at its right end |
| Show schema | path row | path row: it is about the table |
| Open as query | path row | no button (the user, 27 Dec 2026: "open as query button is not required in the table tab."); the tab's menu, the bar end's menu and the palette keep it |
| The hairline before Show schema | path row | gone |

Shortcuts, menus and the palette do not change.

- **Why they were on top.** Phase 22 (TT3, decision 2) removed the output's tab bar from the table tab, so the path row was the only bar left for them. Phase 29 brought a tab bar back (Activity, Rows) and left the commands where they were. Since then nothing speaks for the top.
- **Edit moves too.** It changes the table, but in the result's grid; its strip (Roll back, Commit) opens directly under the tab bar; and in a query tab it stands with Raw, Copy and Export.
- **The run time and find do not go on the tab bar.** A query tab has both on the line under the result. There find takes no room from the tabs, and a fact does not stand among buttons.
- **The query tab** had its commands on the line *under* the result, with their words. It follows (the section above).

## Whose commands they are

Those of the tab in front. The bar always stands in a table tab: it has no dock, no fold and no panel buttons.

| In front | Commands |
|---|---|
| The table's rows | Edit, Raw, Copy, Export |
| Rows opened from Activity ("from 18:42") | Raw, Copy, Export of those rows; no Edit, they are read only |
| Activity | none |
| A failed, refused or cancelled load, or the first load still going | none; Retry and Copy error stand with the error |
| A reload while rows are shown | as before the reload |
| A followed foreign key | the rows it led to, in the same tab |
| A view, or a table without a key | Edit stays in its place, faint, with its reason in the tooltip |

Edit is leftmost, so where it is missing nothing else moves. In a narrow pane the five buttons take about 125 px and never fold; the tabs scroll and are counted, as they do today.

## No text expansion

One rule for every bar: an icon button never changes size. Its name and key are in its tooltip (the kit's own delay, as at the title bar), its accessible name stays, Edit stays filled while on, and a disabled button says why in its tooltip.

Copy also stops growing after a copy ("Copied 500 rows as CSV"): it turns into a green tick, and the words stand on the line under the rows, also after ⌘⇧C.

Places that expand today and would stop:

- Table tab, path row: Edit, Raw, Copy, Export…, Show schema, Open as query.
- Table tab, query bar: Views, the arrow, Copy query, Run.
- Table tab, failed load: Retry, Copy error.
- Query tab, line under the result: Edit. (Raw, Copy and Export show their words all the time; they stay.)
- Schema tab: Show as a map, Show as a list, Find a column, Edit schema, Show rows.
- Edit schema tab: Find a column, Show schema, Show rows.
- Left panels: Filter (Connections, Database, Scripts); Group and sort, Refresh (Database); New connection, New group, Look for databases (Connections).
- Column menu: the button that computes, cancels or refreshes a value.

The terminal and the title bar have none. Retry and Copy error are the only two in the list with no neighbour that explains them; the error text above them does.

Built: `IconButton::in_bar` takes `in_bar_end`'s fixed form and the two become one; `RevealLabel`, `REVEAL_*`, their tests and the hover state in `icon_button.rs` go.

## The query's arrow

- It is there only while there is more to show: the query has several lines, or its one line is longer than the room for it. A one-line query that is cut keeps its arrow.
- **How the bar knows.** It measures the query as one line of code and compares it with the width of the space for query and arrow together. That width does not depend on the arrow, so the arrow can't make itself come and go. A resize across the limit shows it one frame later; it does not flicker.
- **Shut, a query of several lines** is one line, its line breaks shown as spaces, cut at the end. The tooltip, Copy and the open form have it as it is.
- **Nothing jumps.** The arrow stands at the right, before Copy. The query keeps its left edge and Copy its place.
- **Open, then short again:** it closes by itself. The choice is kept: when a filter makes the query long again, it opens again.

## Library

- `QueryBar`: the arrow as above; its own buttons no longer expand. **Every table tab gets this with the next build of this branch**, since it is the component itself.
- `IconButton::in_bar_end`: takes a tone, for Copy's tick.
- `ResultStrip` and `BottomLine`: unchanged; both already take what this needs.

## To build, once approved

- `path_bar.rs`: only Show schema and Open as query. `QueryTab::render_path_actions` goes.
- `table_tab.rs`: the commands become `result_tabs`' trailing; run time and find go to `render_below`.
- `opened.rs`: find moves to the line under the opened rows.
- Copy's words after a copy on the line under the rows.
- The one rule for bar buttons, everywhere in the list above.
- `docs/DESIGN.md` (table tab parts, Open as query's place), `docs/HLD.html`, `docs/PHASE22.md` decision 6 marked as replaced.
