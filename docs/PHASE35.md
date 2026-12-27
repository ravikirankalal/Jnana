# Phase 35: editing a table's schema

Contract. **Third design approved by the user on 27 Dec 2026** ("this looks much cleaner, approved.") and built (next section; the user's words on the second are in it). The first design was approved and built before it: the user saw the first board `edit-schema` (`crates/mocks/src/edit_schema.rs`) live on 27 Dec 2026: "these mocks are perfect, you did a great job. approved." The board now shows the third design. Its first state can be used in the Mocks window.

The user, 27 Dec 2026: "The next phase will focus on the Edit Schema tab. Give me the best design you can think of with the modern, with UX in mind. Following all the standards while keeping it simple to use at the same time. And we are dedicating the whole page just for editing schemas, so things should be as easy as possible. While seamlessly blending with the rest of the app features."

## Third design: approved on 27 Dec 2026

The user, 27 Dec 2026, on the built page: "Review the edit schema design and improve upon it", "right panes should always be closed when in table schema edit tab", "the table details panel can be replaced with what runs, panel". On the second design:

> "Deleting a column is not very easy, and I think the whole table is way too crammed for no reason. And just like primary keys, foreign key column should also have a key but a different color signifying it's a foreign key. Deleting a column is not very easy, it's not very apparent. Indexes, unique, checks, and foreign keys can have tabs below for editing them separately. They should have their own theme and style, just like the table. Somehow the columns in the column table are not looking like columns. It's not very apparent. How can we make sure that to show that they are columns and these are the names of this column?"
>
> "Also, the data types, they can be color coded."
>
> "Also, while setting the type of a column, the type option shown should be differentiated between the compatible ones and non-compatible ones."
>
> "The tabs for foreign key checks in the constraint should be below the columns because I want by default to show the columns. I want the upper part of the page to be dedicated to columns as much as possible. Rest around 25% of the below page can be dedicated to the foreign keys in constraints and the rest."

The board `edit-schema` shows the answer, and the user approved it: "this looks much cleaner, approved." Where it differs from the sections below it takes their place; all else in them stands.

**The page.** From top to bottom: the path row (where it is; from the first change "4 changes", "1 will be refused", Discard, Review SQL; one count everywhere, the changes that will run); the table's name, the biggest thing on the page, and its comment, both edited in place; the columns; the tabs.
- **Two parts.** Columns have three quarters of the height, always in view; the lower part has a quarter and stays at the foot, also under a table of five columns: it would move with every column added otherwise, and the user asked for the room to be the columns'. The edge between them is dragged, or moved with ↑ ↓, and remembered; a double click goes back to a quarter. Each part scrolls by itself. In a low window the lower one gives way first, down to its tabs.
- **Air.** Lines and heads of 32 px, the app's text size, room round the page. At 900 px height about 14 columns are in view, and in the quarter below the tabs, a head and three lines; so the button that adds to a tab stands in the tabs' row, not in a line of its own.
- **A table that looks like one.** A frame, a head on a ground of its own, a line between the columns and between the lines (the theme's rows have none), every value under its heading. An empty cell shows "—" and says under the pointer what is missing. Columns are as wide as what they hold and can be dragged.
- **A line is a column of the table.** "Columns" and their count stand over it, "#" is its place, and its name is the strongest thing in it; the type follows in the code face, all else is plain.
- **Dropping.** A bin at the end of every line, always there, red under the pointer; a dropped line stays, struck through, with the way back in the same place. Also in the line's menu (Index on this column, Drop, Undo changes, Copy name) and ⌘⌫. The bin is Lucide's trash; the minus stays the mark of what is deleted.
- **Adding.** New column is the last line of the columns, always in view, and ↵ on the last one adds the next.
- **Keys.** The first cell shows a key for the primary key and one for a foreign key, in the schema map's olive and apricot, with different heads; its tooltip and name say which and where it points.
- **Tabs:** Foreign keys (columns, points to, on delete, name), Indexes (columns, method, name), Unique (columns, name), Checks (condition, name). Each has its count, a dot while something in it is changed and a triangle while something will be refused, in front or not. An empty one says so in one sentence. "Points to" in the columns is the quick way to a foreign key over one column; it is the same key, and both show it. A new foreign key goes from its columns to what it points to. A change pressed in What runs brings its tab forward.
- The primary key has no tab: it is said at its columns. Its name can't be changed here.

**Data types by colour** (`TypeFamily`, from `ValueKind`): numbers sky, dates and times orchid, true or false pink, what programs read (JSON, bytes, UUIDs) cyan; text is plain ink and the database's own or unknown types are muted. Six families for eight kinds, because no more hues are free beside amber, red, green, the two keys and the actors; JSON, bytes and UUIDs are one since people don't read them. Each has a glyph, so colour never stands alone, and 4.5:1 on every ground. The same in the list of types. A changed type has its new family's look and the dashed frame. Table details, the results' heads and the map can take it over later.

**Types that fit.** For a column that has values the list has three groups: "Every value fits" (its type now first, then types used in this table, then the others), "Depends on the values" (with what may happen: "too large is refused", "rounded"), "Can't be converted as it is" (muted, with the reason: "needs a USING"). The last can still be chosen: the user may draft it and take the SQL elsewhere, and the cell, the tab and the statement then say that it will be refused. Typing lights the entry typed whole, else the first that matches, and those that fit come first. A new column has no values, so its list is plain. The same for Points to: columns of another type come last, with their type.

**What runs is a panel of the app,** in the place of Table details: same head, edge and limits, ⌘I and the same button, which in this tab say "What runs". Table details is never shown here.
- Its head has the title, the number of statements, Copy SQL and Close. At its foot stand what a failure leaves behind and Apply. **Apply is nowhere else, so nobody sends what isn't in sight.**
- ⌘↵ or Review SQL opens it; ⌘↵ with it open applies. Where Apply asks first (Production, a drop), ⌘↵ opens the question and never answers it: that takes its own button. A key held down counts once. The keyboard stays in the table.
- Closed at first. Then as the user left it, one setting for all Edit schema tabs, kept apart from Table details, with its own width (390 px at first). An opening by Jnana isn't kept as the user's choice.
- It opens by itself for a run and for a failure, at that statement; for a tab behind another, when the user comes back to it. Closed during a run, the path row says "Running 2 of 4" and has Stop.
- BEGIN, the lock limit and COMMIT are one line that names them and opens. The selected change is lit in the statements, in words and in SQL; a press on a change goes to its cell.
- **Narrow:** the choice "Table | What runs" goes. The table keeps about 500 px while the panel gives way down to its least width; where both don't fit, the panel covers the table until it is closed.

**Typing**
- A list opens on typing, ↓ or a double click, not when ↵ or Tab only arrives at the cell.
- Type takes what follows a type: `numeric(10,2) not null default 0` fills three cells.
- **Tab, decided once:** Tab and ⇧Tab open the next cell that is typed into, as in the grid, without its list and with its value selected. Not null isn't typed into, so there Tab selects the box: Space turns it, ↵ goes to the line below, and the next Tab opens the cell after it. The window's root has Tab for the next control, so the page sets `DRAFT_BOX_CONTEXT` while a box is selected and has the keyboard, and only then. From any other closed cell Tab leaves the sheet.
- In a key's columns a comma takes the lit entry, a click adds one and the list stays, ↵ is the end. An index opens to be added to, not to be typed over.
- A new column that points somewhere takes that column's type, unless the user chose one.
- A list shows all there is and scrolls, the lit entry in view, and says what a type holds.
- "delete too (CASCADE)", "set to nothing (SET NULL)": both names are shown and taken.
- Not null is a box and one click turns it. Key is selected by the first click and turned by the second, or by Space.

**Said once, where it is true**
- What will be refused has a mark in its cell and is counted in the path row; its reason is at the statement and, while the panel is closed, in the line under the sheets. To the refusals known today come: a new column that is not null without a default while the table has rows ("orders has rows: give weight a default, or this will be refused."; MySQL fills it instead, and that is said), and a target of another type.
- Amber only for what will be refused, what blocks others or a run that stopped; red for what is lost or was refused; everything else is muted.
- Who may not apply is told on opening, in the path row's place for the draft.
- After Apply the sheets stay, locked, until the table is read again. The checks run again when the tab is shown, on Refresh and before Apply.

New parts: `DraftSplit` (with `DraftShare`), `SheetTabs`, `DraftTitle`, `DraftStatus`, `DraftWidths`, `TypeFamily` and `TypeMark`; `DraftSheet` (`roomy`), `PickList`, `MenuRow`, `ChangePlan`, `ApplyBar` and `ConfirmPopover` have new builders. The app's right-hand place (`crates/app/src/workspace/path_bar.rs`) has to hold a panel given by the tab in front.

## The idea

The table on the left, edited like a grid. The statements on the right, and they are the real ones. **The same list is the plan before, the progress while it runs, and the report afterwards.** Nothing is sent until the user applies it.

## The page

- **Left, three sheets of one make,** under each other, no tabs and no forms:
  1. The table: its name and comment.
  2. Its columns: key, name, type, not null, default, points to, comment. The main thing, so it has the room; it scrolls when the others need theirs.
  3. Its keys and indexes: foreign keys, indexes, unique, checks and the primary key, with their columns, target, rule and name.
- **Everything is a cell.** One way to edit all of it: the grid's. The last line of a sheet adds: "New column", or "Foreign key, Index, Unique, Check".
- **Right, "What runs":** Copy SQL, Discard, Apply; what a failure would leave behind; then the statements in order. Each says its changes in words, then its exact SQL, then what it costs or loses.
- **No Table details here.** The user: "Also right panes should alwasy be closd when in table schema edit tab. i am talkin about table details panel on the right." Then: "the table details panel can be replaced with what runs, panel." So while this tab is in front, Table details is closed however the tab came there, and nothing opens it (button, ⌘I, palette, menu, the Database panel's row menu); nothing is kept for the next tab, whose panel is as the user had it. The edge is the tab's own panel's: its width and open state are remembered on their own (starts closed, one setting for all Edit schema tabs), and the button and ⌘I mean it. Until "What runs" stands there, nothing does.
- **A change is dashed.** In the table tab a colour behind a value means "run, not committed" and dashed means "typed, not run" (PHASE32). A draft is the second, so it looks the same. Plus, pencil and minus in the margin say what will happen to the line. A dropped line stays, struck through, until it has run; a dropped new line just goes. The button at the line's end takes back everything in that line.
- **Pressing a change** on the right goes to its cell.

Why not a form or tabs for indexes and keys: they hide what was changed, and a key belongs beside its column. A foreign key over one column is therefore also a cell of that column.

**From the best tools** (public pages, 27 Dec 2026). Taken: edits in place in a structure grid and one commit (TablePlus), the script in sight while editing (DataGrip), targets of a key offered from the catalog and engine limits known (Beekeeper Studio, DBeaver). Avoided: a tab or a form for each kind of thing, a script seen only at the end, and a control shown disabled because the engine lacks it.

## A tab of its own

Yes: "Edit schema" is its own tab kind, one for each table and connection, beside the table tab and the schema tab.
- The user asked for a whole page only for editing.
- It holds a draft. The schema tab holds nothing, so closing it never asks; that stays true.
- The map or the rows can stay open while editing.

**There and back:** the board's `entry_points` lists every place. The path row has Show schema and Show rows; leaving keeps the draft. After Apply the schema tab, table tab, panel and Table details read again.

**New table: the same page, yes.** The name is open to be typed, one column is there (`id`, the engine's identity, primary key; it can be dropped like any other), and the plan is one CREATE TABLE with its indexes and comments after it. Nothing is marked as added: everything is new. After it ran the tab is that table's.

## Typing

| Cell | What it takes |
|---|---|
| Name | Text. Quoted only where the server needs it. A name in use is said at the cell |
| Type | Typing filters: types used in this table first, then the engine's own, then the database's (enums, domains). Anything else can be typed; the server decides. Length and digits are typed with it: `numeric(12,2)` |
| Not null, Key | Space or a click |
| Default | An expression as the server gets it; "identity" is offered for a whole-number key |
| Points to | Typing filters tables; only primary key and unique columns are offered, those of the same type first. Emptying it drops the key |
| A key's columns | Typing filters the table's columns; a comma adds the next. Order counts |
| On delete | The engine's own choices, in words: refuse, delete too, set to nothing |

A name for a new key or index is made as the engine would (`orders_courier_id_fkey`) and can be typed over.

**The list under a cell** opens with typing, ↓ or a second click, not on arriving, with nothing lit: ↵ then keeps the value and goes on, so going over cells never changes one. Typing filters and lights the best match; ↑ ↓ choose. It shows eight entries and says how many more typing finds. In a key's columns a comma takes the lit entry, a click adds one and the list stays, ↵ with nothing lit finishes, and reopening puts the caret after what is there. One ↵ takes the lit entry, keeps it and goes on as ↵ does in the grid; Tab does the same and goes right; a click on an entry keeps it too. Only an entry that needs something typed (`varchar(n)`, `numeric(p,s)`) stays open with that part selected, and the plan doesn't change until ↵. Esc closes the list and keeps the typed text, so a type that only begins like a listed one can be typed; the next Esc drops what was typed. A click elsewhere keeps what stands in the field, as in the grid. The same for Points to, a key's columns (a typed comma adds the next) and On delete.

**What can't be kept** goes back to what it was, and the cell and the line under the sheets say why: a name or type emptied, a target that isn't a key or unique column. The keyboard stays on that cell.

**A new line** exists once it has a name: left without one it goes, and leaves nothing to undo. Adding and naming it are one change.

On Oracle a plain name typed in lower or mixed case becomes upper case, as Oracle reads an unquoted name; one typed in double quotes stays as typed, and an existing name is never changed by this.

## What runs

**A draft, applied at once.** PHASE32's rule for rows ("runs at once, Commit ends it") can't be kept here: MySQL, MariaDB and Oracle commit at every DDL statement, and on PostgreSQL a table altered and left open blocks everyone until the user comes back.

**On PostgreSQL Apply ends with COMMIT,** written in the plan as its last line. This is the one place where the rule "every edit needs its own COMMIT" gives way. Waiting for a second click would hold a lock that stops all reads of the table.

**Order,** so that a failure in the middle costs least:
1. Drop checks, indexes and foreign keys that must go first.
2. Rename (PostgreSQL and Oracle want each alone).
3. All other column changes in one ALTER TABLE where the engine can. Fewer table rewrites, and on MySQL and MariaDB (InnoDB) one statement is all or nothing.
4. New keys, indexes and checks, each alone: these fail on the data, so what failed is clear.
5. Comments, where they are statements of their own.
6. **What deletes values comes last.**

**Names:** every table is written with its schema, in every statement, and each name is quoted only where the engine needs it, reserved words included. After its rename a column has its new name in the statements that follow. **A dropped column is dropped by the name the server has;** whatever else was changed in it leaves the draft (undo brings it back).

| | PostgreSQL | MySQL, MariaDB | Oracle |
|---|---|---|---|
| Said above the plan | "All or nothing: it runs in one transaction. If a statement fails, the table stays as it was." | "MySQL can't undo a statement that has run. If one fails, those before it stay." | The same, for Oracle |
| Sent before it | `BEGIN; SET LOCAL lock_timeout = '10s'` | `SET SESSION lock_wait_timeout = 10`, put back after | `ALTER SESSION SET DDL_LOCK_TIMEOUT = 10`; not put back, the session ends after Apply |

Oracle doesn't obey this limit everywhere and the old value can't be read, so Jnana also cancels a statement it sees waiting on another session for 10 s; where the user can't see the wait (no access to `V$SESSION`), and for adding a column, which says it waits until other sessions are done, Stop is the user's.

With one statement the MySQL and Oracle line is not shown: there is nothing in the middle. All of this SQL is in the plan. It goes to Activity and History as the user's own.

**The session.** Apply takes a free connection of its own, never one with an open transaction, because MySQL and Oracle would commit it.

**Before it runs** the table is read again and compared with what the draft was made on.

**Asked first,** at the button, only when a value would be deleted or the connection is Production: what goes, how many rows, on which connection. "Keep editing" has the focus. No typed name: the plan is already in sight.

**While it runs** each statement takes its state in the same list; the cells are locked; the button is Stop. After 3 s of waiting: "Waiting for another session's lock on orders. New queries on it wait too." After 10 s it gives up, nothing is lost, and Apply is there again.

**Stop:** PostgreSQL undoes all. Elsewhere the running statement is cancelled and those before it stay, which the page says.

**A failure** opens the statement with the server's words, what they mean where Jnana can tell, and a way to the cause ("Show those rows" opens the table tab with that filter). PostgreSQL: nothing changed, the whole draft stays. Elsewhere: what is done is part of the table now, the draft keeps the rest, and the button says "Apply the 2 left".

## Said where it is true

At the statement and, for the selected cell, on the line under the sheets. Only from facts read; a number from statistics says "about".

| Change | Said |
|---|---|
| Drop a column or table part with values | "Deletes its values in about 48,200 rows. After COMMIT they can't be brought back." |
| Drop a primary key's column | "The primary key goes with it. Without one, rows of this table can't be edited in Jnana." Keys and indexes that go with a column are struck through in their sheet too. Tables that point to it are named: they refuse the drop |
| Not null, with empty values | "212 rows have no note, so this will be refused." Show those rows |
| Shorter or narrower type | "17 values are longer than 20." Whether they are refused or cut is the engine's: say which |
| A type change that rewrites | "Rewrites the table (about 2 GB); nobody can read or write it meanwhile", with the size and only on engines and types known to do so |
| Not null, a check or a key on a large table | "Reads the whole table; writes wait meanwhile" |
| An index on a large table | "Writes to the table wait until it is built" (PostgreSQL) |
| Rename or drop used by views | The views named. PostgreSQL follows a rename and refuses the drop; MySQL and Oracle leave them broken |
| Foreign key with rows that point nowhere | "3 rows of orders have a customer_id that customers doesn't have." Show those rows |

The counts are reads on the user's table. They run when the change is made, on the metadata session, with a 3 s limit; past it: "Not checked: the table is large." They are listed in Activity like Jnana's other reads. If a rule's truth isn't known for a server version, nothing is said.

## Each engine shows only what it has

What it can't do isn't there, not even disabled.

| | PostgreSQL | MySQL, MariaDB | Oracle |
|---|---|---|---|
| Reorder columns (drag, ⌥⇧↑ ⌥⇧↓) | No (new table: yes) | Yes | No (new table: yes) |
| On delete | refuse, delete too, set to nothing, set to default | refuse, delete too, set to nothing | refuse, delete too, set to nothing |
| Checks | Yes | Where the server enforces them | Yes |
| Comments | Statements | In the column | Statements |

A change restates only what it must; MySQL's MODIFY restates the whole column, so the build reads all of it first (collation, ON UPDATE, generated) and refuses to edit a column it can't restate in full, saying why.

## Hard cases

| Case | What happens |
|---|---|
| Changed by someone else | Found before Apply and on Refresh. The sheets take the new table, the draft stays on top: "courier_id was added by someone else." A change whose column is gone or now differs is marked and must be redone or taken back; until then Apply is off |
| A view | No "Edit schema" for it: a view is a query, edited in a terminal |
| No permission, or a read-only connection | The page opens and a draft can be made; Apply is off with the reason ("Only app_owner can change orders"); Copy SQL works, to hand it to who can |
| 200 columns | Only lines in view are drawn; ⌘F finds; ⌥↓ goes to the next change |
| Connection dropped, not applying | The draft stays; Apply connects first and says so |
| Connection dropped while applying | Never guessed. The table is read again when it is back: what is there leaves the draft, the rest stays |
| Closing the tab with a draft | "Discard 4 changes to orders?" Keep editing, Discard |
| Closing while it is being applied | ⌘W, × and Close others leave the tab open and say why. Close connection, Quit and Restart to update list it first in their own cards: "orders is being changed. Stopping undoes it all." (PostgreSQL) or "What has already run stays; the rest won't run." Cancel keeps it running and has the focus. On confirming, the run is stopped and its report awaited (5 s at most); without one they go on, and the draft kept is read against the table before anything else when next opened |
| Quitting, a restart | No question: the draft is kept with the tab, as an untitled query's text is, and compared with the table when the tab is shown |
| Table dropped or renamed elsewhere | Said, as in the schema tab; the draft stays and its SQL can be copied |
| A column Jnana can't describe in full (generated, a special type) | Shown and droppable; its other cells are read-only, with the reason |

## Keyboard and screen reader

- Arrows move over all three sheets, down from one into the next. ↵, F2 or a character opens a cell; Tab and ⇧Tab go right and left, over a line's end to the next line, and close at the sheet's end; ↵ opens the cell below with its value selected, and on the last column adds the next; Esc drops what was typed. All as in the table tab's grid, dropped lines passed over. In a list ↑ ↓ and ↵ are the list's ("Typing").
- ⌘⌫ drops a line, ⌘Z and ⇧⌘Z undo and redo (the draft only), ⌥↑ ⌥↓ go between changes, ⌘F finds a column, ⌘↵ applies. All mean the same elsewhere; none is new but ⌥⇧↑ ⌥⇧↓, on engines that reorder.
- Each line says what will happen to it, each cell its heading, value and what it was; each statement its number, state and changes. Progress and failures are announced.
- **Narrow:** below about 1,000 px the page shows the table or "What runs (3)", chosen above, with Apply and the most serious warning over both. Never cut off, never two scrollbars across.

## Agents

In the first version agents only see it: `list_tabs` names the tab, its table and how many changes wait. No tool edits the draft and none applies it. An agent that wants to change a schema runs DDL in its terminal and the user decides on the card, as today; if it does so while a draft is open, the user meets it as "changed by someone else". Later an agent may put changes into the draft, marked as its own; applying stays the user's.

## Left out of the first version

Triggers, partitions, storage options, collations, grants, generated columns (shown, not edited), expression and partial indexes (shown, droppable), CREATE INDEX CONCURRENTLY and online-DDL options, USING expressions, filling empty values, moving a table to another schema, duplicating or dropping a table, editing views, several tables in one draft, and drawing on the map.

## Parts

New in `jnana_ui::system`, each with headless tests: `DraftSheet` (`DraftRow`, `DraftCell`), `ChangePlan` (`PlanStep`), `PickList`, `ApplyBar`. `DiffKind` gives its mark to all of them, so a change looks the same everywhere.

To build: in `crates/db` the full description of a table, the draft, the diff and each engine's statements (`Dialect`), pure and tested without a server; in `crates/schema` the tab; in `crates/app` and `crates/explorer` the tab kind, entry points, close, restore. The board's SQL (`edit_schema/live.rs`) is only enough for the mock. `quote_ident_standard` (`crates/db/src/sql.rs`) quotes by the editor's keyword list, which lacks about 30 of PostgreSQL's reserved words (`collate`, `placing`, `verbose`, `similar`, `both`…): complete it for quoting before these statements rely on it.

**Tests.** Pure: each change on each engine gives this SQL; the order; what deletes comes last; a draft put on a changed table. Screen: typing, Tab, ↵ on the last column, drop, undo; a refused statement; Production asks; closing asks; restore. Live, on all three: every change of the page made and read back; a failure in the middle; a lock held by another session; MySQL's MODIFY loses nothing; views after a rename.

**To verify before building on it:** the 10 s lock limit on each engine and that it is put back; which type changes rewrite on which versions; combined ALTER TABLE clauses on MariaDB and Oracle; how each engine reports missing rights beforehand.

## Settled

As recommended, with the approval of 27 Dec 2026; the user may still change them.

1. **Apply commits by itself on PostgreSQL** (its COMMIT is in the plan): waiting would block everyone else on that table.
2. **A draft survives quitting,** like an untitled query.
3. **New table is in the first version:** it is the same page and little more work.
