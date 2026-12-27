# Phase 36: the table tab's bars

Board `table-result-bar` (`crates/mocks/src/table_result_bar.rs`). **Approved 27 Dec 2026** (the user: "Looks right").

**Built** in the table tab: the commands on the result's tabs (`QueryTab::result_commands`, one builder that a query tab can use too), the line under the rows, and the table tab's buttons at a fixed size. Still asked of the user, so not done: whether a query tab's commands move up too, and whether the sliding label goes from the other bars (the list below).

The user, 27 Dec 2026:

> "In the primary table tab, when the results are being shown, many of the icons and buttons that could be on the result tab bar are still in the topmost bar. Don't need to move all the icons and buttons, but some of them need to move to the result tab bar."
>
> "Also remove in place text expansion for all these buttons."
>
> "Also, in the same place where the raw query is being shown, down button need not be shown when the query is only one line."

## What moves, what stays

| | Today | Proposed |
|---|---|---|
| Edit, Raw, Copy, Copy as ▾, Export… | path row | right end of the result's tab bar, same order |
| Run time | path row | the line under the rows: "First 500 rows · 12 ms" |
| Find (⌘F) | path row | the line under the rows, at its right end |
| Show schema, Open as query | path row | path row: they are about the table |
| The hairline before Show schema | path row | gone |

Shortcuts, menus and the palette do not change.

- **Why they were on top.** Phase 22 (TT3, decision 2) removed the output's tab bar from the table tab, so the path row was the only bar left for them. Phase 29 brought a tab bar back (Activity, Rows) and left the commands where they were. Since then nothing speaks for the top.
- **Edit moves too.** It changes the table, but in the result's grid; its strip (Roll back, Commit) opens directly under the tab bar; and in a query tab it stands with Raw, Copy and Export.
- **The run time and find do not go on the tab bar.** A query tab has both on the line under the result. There find takes no room from the tabs, and a fact does not stand among buttons.
- **A difference that remains.** In a query tab the commands stand on the line *under* the result, with their words, not on its tab bar. This phase does not change that.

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
