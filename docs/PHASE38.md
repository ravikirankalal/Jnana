The "Follow tabs" line described below was removed in 0.1.0-alpha.39.

# Phase 38: Table details

Board `table-details` (`crates/mocks/src/table_details.rs`). **Approved 27 Dec 2026** (the user: "mocks are approved") and built. Every state on the board can be used; nothing is read from a server.

The user, 27 Dec 2026:

> "New task, i want to add a frequenty used section in right side panel, in column details panel."
>
> "we should be able to switch the table in right side pane any time it is open."
>
> "frequently used columns of the table being shown"
>
> "while you are at it, also review the design of the table details right side panel and improve upon it."

## What was there

**Works, and stays:** one line per column, only the lines in sight built; a part is read when it is first shown and kept 5 minutes; Copy and Insert at the cursor; the size at the foot; the panel follows the tabs.

**Doesn't work:**

- The panel can't be asked for another table. It shows what the tabs or the tree happen to say.
- "FK" says that a key leads somewhere, not where. That is two tabs away, as words that can't be pressed.
- "null" or "not null" on every line: the same two words 40 times, louder than the types.
- All 200 columns must be scrolled through to find one.
- Defaults are only in a tooltip, the row's commands only under the pointer. Nobody finds them.
- Amber letters for keys and grey types: another language than the Edit schema tab, the schema map and the tab bar.
- Four tabs, and what belongs together is split: a unique key is under Indexes and under Constraints; who points here is nowhere.
- A failed read gives no way on. "Not connected" has no Connect.

## The design

One idea: **the panel can be walked.** A foreign key shows where it leads and goes there, inside the panel, while the work beside it stays.

| Place | What it has |
|---|---|
| Head | The table's icon and name, which is the button that changes it (its schema is in the tooltip and the accessible name, not written); Refresh. Show rows and Edit schema are in the Database panel's menu, the palette and the tab's menu (the panel closes with the details button at the tab bar's end, ⌘I, the menu or the palette) |
| Why this table | A line only for a table you chose: "Stays on customers. The tab in front is orders." with **Follow tabs** |
| Columns | Filter, Copy all names; Frequently used; the list |
| Keys & indexes | Leads to, Points here, Indexes, Checks. Two lines each: the columns, then the name and rule |
| DDL | As before |
| Foot | The chosen column whole; then rows and size |

**A column's line:** key (olive or apricot, two shapes), name, where its key leads, type in its family's icon and colour. That it can be null is said at the foot only (the user, 27 Dec 2026: "null column is not required in the colum details panel"). Pressing the line chooses it: its commands stay in sight, and the foot tells its whole type, default, key, indexes and comment. Double-click inserts the name, or opens Edit schema, as today.

**Narrow** (262 px): where a key leads is cut first, then the type, the name last. **Wide** (562 px): the same, with nothing cut.

**Dropped:** "not null", the PK and FK letters, the fourth tab, "table" and "view" as words (the icon says it), the word on Copy all names, "References …" at the foot (now lines that can be pressed).

## Switching the table

- The name opens a list with the keyboard in its field: five **Frequently opened** tables (the Database panel's list, numbers and words), then every table and view by schema, the session's first. Typing makes one list: names that begin so, then those that contain it, most opened first. ↑ ↓ ↵ Esc. A dot marks what is open in a tab. The list is virtual.
- No "recent" group: the dots and Frequently opened already say it.
- **⌘⇧I** (free today) opens the panel with the list; so does the palette, "Choose a table for the details".
- **A choice stays** while tabs change, until Follow tabs, or until the front tab's own table is chosen, or the panel is closed. Comparing is why one chooses; a choice that vanished with the next tab would have to be made again each time.
- **It can't mislead:** while it stays, the line under the head says so and names the table tab in front.
- Going along a foreign key, and "Table details" in a table's ⋯ menu, are choices too. A click in the tree is not: it moves the panel only while it follows.
- Insert at cursor works with the chosen table while a query tab is in front.
- A choice belongs to its connection and comes back with it. It is not kept over a restart.
- Dropped or renamed since: said, with Follow tabs. Tables not read yet: the list says "Reading the tables…".
- An Edit schema tab keeps What runs in this place, unchanged. An agent's step never moves the panel or ends a choice; the automation driver's read of the panel gets "kept".

## Frequently used and pinned

**Changed once built (27 Dec 2026).** The user, on the open panel: "collapse icon or button is not available for All columns section. Because of that it is gettingn hard to know where the frequently used tables section." And: "We should also be able to pin columns in all columns section, pinned clumns should appear in frequently used, we can call it frequently used and pinned." And: "use count need not be shown in frequently used columns, it will confuse the user." So the use count, its "uses, last 30 days" and `ColumnRow::uses` are gone: the count only decides the order. A line in the upper section shows what the same column shows below.

- The section is always called "Frequently used and pinned". First the pinned columns, in the order they were pinned, all of them; then the five used most in the last 30 days that aren't pinned.
- **It stands fixed above** "All columns", which alone scrolls; it takes at most 45 % of the height and scrolls by itself, so the list keeps at least four lines.
- **Both headings fold,** drawn as section headings; "All columns" says how many it has. Each fold is remembered, once for all tables. With one folded the arrows walk what is in sight. While the filter has text there are no sections and no folds.
- **Pinning:** the pin on a column's line (with Copy and Insert), in its menu ("Pin column", "Unpin column") and on the chosen line. A pinned column's pin stays in sight, above and below; pressing it unpins.
- **Kept** per connection, schema, table and column name in `favorites.json`, with the favorite tables: a merge of connections moves them, a deleted connection's stay unused, older files read. Clear history leaves them. A column that is gone isn't shown; its pin is kept. Every window follows. Agents neither pin nor unpin; the driver's read says which are pinned.
- **The filter stands on every table** (the user, 27 Dec 2026: "also filter columns is appearing only for tables with frequently used columns."); its field says how many columns there are.
- **From 12 columns** on the columns used most stand on top; with nothing pinned or counted there is no section and no heading. **With a pin the section stands on every table.**
- A column that was renamed or dropped is left out: only the table's columns now are asked for.
- **What is counted:** `History::frequent_columns`: runs whose query names the column, and uses in a table tab. A table tab records, by name only, the columns of each new filter or sort (user or agent) and of the cells a commit wrote; restored tabs, landings, pages, re-runs and newly added rows count nothing (`History::record_column_use`). `SELECT *` names no column.
- **The same name in two schemas:** the old count (`often_used_columns`, which completion uses) mixes them. The new one takes the schema; a query that names none counts for the table the session's schema means, as in Frequently opened.

## What it costs to read

- Everything but two things is read already. PostgreSQL and MySQL bring all parts at once; Oracle reads part by part, so "Keys & indexes" asks for two there, and where its keys lead comes with the constraints (the arrow appears a moment after the column).
- **Points here:** from the connection's foreign keys (`ForeignKeys`, shared with the schema tab), read once, when Keys & indexes is first shown.
- **Comments** are not read today. PostgreSQL and MySQL give them in the queries already made, no extra trip; Oracle needs one more join and one small query. The Edit schema tab reads them already.

## Library

- New: `ColumnRow`, `ColumnsHeading`, `LeadsTo` (`rows/column_row.rs`); `ObjectHead` (`chrome/object_head.rs`); `FindList` (`chrome/find_list.rs`), since `PickList` belongs to a cell, has no field and builds every line.
- Used as they are: `Band`, `FactList`, `ListRow`, `ObjectMark`, `EmptyState`, `ErrorNote`, `ExactText`.

## Built

- `crates/explorer/src/inspector.rs` and `inspector/` (head and why line, list of tables, columns, keys, DDL). The shell tells the panel what the tabs stand on (`Inspector::sync`, `DetailsContext`) and keeps a choice per connection; the panel asks it with `Intent`s (`ChooseDetails`, `FollowTabs`, `FoldFrequentlyUsed`).
- ⌘⇧I, the palette's command, the fold in `PaneLayout` (the shell); comments in the three reads (`jnana-db`).
- Decided while building: the table's comment is one line at the foot over rows and size (whole under the pointer); a generated column's expression is "Computed" at the foot; the filter's ↑ ↓ walk the list, ↵ does what a double-click does, Esc empties it and then gives the keyboard back.
