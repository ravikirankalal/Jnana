# Phase 33: following foreign keys in a table tab

Built and tested on Linux with PostgreSQL, MariaDB and Oracle; macOS not yet. The user approved the board `foreign-keys` (`crates/mocks/src/foreign_keys.rs`) and the recommended choices at the end of this plan on 26 Dec 2026.
The user, 25 Dec 2026: "I want to add foreign key navigation to the table tab results."

## The idea

Following a key stays in the same tab, and a **trail** over the query names every table on the way: `orders status = 'held' › customers id = 118 › refunds customer_id = 118`. Going back shows a table as it was left (rows, scroll, selection, filter) and runs nothing.

## How it works

**Out.** A key column's header says where it leads: `bigint → customers`. Cells at rest carry nothing. The cell under the pointer, and the selected one, show an arrow at the left end (values are right-aligned, so nothing moves). Click the arrow or press **⌥↵** (Alt+Enter); the line under the rows says it first. A click still selects; a double click, ↵ and F2 still edit. ⌘-click and Shift-click already pick rows, so they can't follow. ⌥↵ and ⌥⇧↵ are bound nowhere today.

**In.** ⌥↵ on any other cell opens a menu: where this row leads, then the rows that point to it, one line for each key ("orders by customer_id", "orders by billed_to"). An `id` that others point to shows ⌄ instead of the arrow. Nothing is counted until **Count rows** is chosen, since a key column often has no index; then one count runs at a time, in Activity, and Esc stops the rest.

**Landing.** The key becomes an ordinary filter: a chip that can be changed or removed, with its SQL in the query line and Activity. The first row's key cell is selected, so ⌥↵ goes on from there.
- **⌥⇧↵**, or a middle click on the arrow, opens a new tab, to compare. Following never re-filters a tab already open on that table.
- **⌘[ and ⌘]** step along the trail first, then through tabs as today. Rows come back to say when they were read ("from 18:42"); ⌘↵ reads them again.
- The tab reads "orders › customers" and is still the orders tab: choosing orders in the Database panel returns to its start; choosing customers opens its own tab.
- A trail keeps 20 tables, the start always. After a restart the tab reopens on orders.
- Landings stay out of Recent views (they would fill its ten places) until the filter is changed, and out of Frequently opened.

| Hard case | What happens |
|---|---|
| Key of several columns | All become filters, hidden columns included; any NULL among them, no arrow |
| NULL | "NULL points to no row" |
| Two keys on one column | The header says "→ 2 tables"; ⌥↵ opens the menu |
| Its own table, another schema | The same; another schema is named (`audit.logins`) |
| Table not readable | The server's error where the rows would be, the trail above it |
| Row not there | "No customers row with id = 118 … may be deleted, or hidden from you", with Back to orders. No cause is claimed |
| Changes not committed here | Opens in a new tab and says so first, so the changes stay in view. The value on screen is followed; "not there" adds that uncommitted rows can't be seen from another tab |
| Leaving a table on the trail with open changes | The question closing a tab asks: Commit, Roll back, Keep editing |
| Long value; one that couldn't be shown | The whole value is used; one not shown can't be followed |
| No keys declared, views | No arrows; the menu says "No foreign keys found". On PostgreSQL it adds that a partition's keys are on the whole table, since partitions' copies aren't read |
| Oracle names | As the dictionary spells them, quoted by the query |
| Keys changed since read | Read again after DDL in Jnana, a reconnect, Refresh, or a follow that fails on a missing table or column |
| Grouped rows, your own statement's rows | Nothing to follow |

**Speed.** Keys are read once for each connection and schema, on the metadata connection at the lowest priority, after the first table tab's rows are in; columns don't change width when they arrive. Other schemas are read when the menu first opens, which says so (all schemas at once can be slow on Oracle and MySQL 5.7). No row is fetched ahead: following out is one lookup by key.

**Agents.** No new tool: `relations` gives the keys, `open_table` and `table_query` do the rest, in the table's own tab. `tab_state` gains the table on show and the trail, and a user's step makes an agent's next call on that tab `tab_changed`, so no agent edits a table it did not mean.

## Tickets

| # | Work | Files |
|---|---|---|
| 1 | Keys for each connection: read, share, forget; out and in for a table | new `connections/src/keys.rs`, beside `catalog.rs` |
| 2 | A tab's stops: table, query, outputs and `ResultsControls` swap together. `table_target()` is the table on show; new `home_target()` serves title, restore, reopen and "one tab per table" | new `query/src/tab/trail.rs`; `tab.rs`, `tab/{table_api,editor_sync,table_tab}.rs`; `app/src/workspace.rs`, `workspace/{agent_ui,restore_ui,reopen_ui,merge_ui}.rs` |
| 3 | Header words, the arrow (built for two cells at most), the bottom line, "row not there" | `query/src/grid/{delegate,header,columns}.rs`, `grid.rs`, `table_query/render.rs` |
| 4 | Following, the menu, counts, right-click items, new tab. ⌥↵ does nothing while a cell is typed into | new `query/src/table_query/follow.rs`; `tab/{results_ui,output_ui}.rs`, `table_query/views_ui.rs`, `ui/src/actions.rs` |
| 5 | ⌘[ and ⌘] through the trail; palette and View menu "Follow foreign key"; a second tab for a table | `app/src/workspace.rs`, `palette/commands.rs`, `menus.rs` |
| 6 | The table on show in `tab_state` and in what decides `tab_changed` (today only filters, sorts, limit and edits) | `app/src/agents/tab_state.rs`, `table_tools/state.rs`, `docs/AGENTS.md` |
| 7 | HLD, DESIGN and the shortcut lists | docs, `CLAUDE.md`, `ui/src/actions.rs` |

Order: 1; 2 and 3 together; 4; 5 and 6; 7. Ticket 2 is the risky one. Written with the board: `Trail`, `ColumnHeader::points_to`, `AppIcon::Follow`.

**Tests**, headless at screen level: back keeps rows, scroll, selection and filter and sends nothing; each hard case sends the right SQL or none; clicks and ↵ unchanged; late keys move no column; ⌘[ order; home table chosen in the panel; restore; `tab_changed`. **Live**, all three databases: both directions, another schema, a partition (the seeds need a table that points to itself and a two-column key).

## Left out, and why

- **Query tab results:** which table a column came from isn't known for sure.
- **Changing a key by picking a row:** editing, with rules of its own.
- **A diagram:** another screen; the menu answers "what is around this row".
- **Many rows at once:** needs an "in" filter, which the bar lacks.

## For the user to choose

1. **Where following lands:** the same tab with a trail (recommended), or each table's own tab.
2. **Header:** "bigint → customers" (recommended: readable without touching anything), or a small key mark.
3. **⌘[ and ⌘]:** the trail first (recommended), or tabs only and the trail by mouse.
4. **Guessing keys by name** (`customer_id` → `customers.id`): not in this version (recommended); later, off by default and marked as a guess.
5. **A quick look without leaving:** not in this version (recommended): ⌥↵ then ⌘[ is two keys, and exact.
