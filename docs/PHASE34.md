# Phase 34: a table's schema on an isometric grid (an experiment)

Built. The user saw the third version of board `schema-map` (`crates/mocks/src/schema_map.rs`) live on 27 Dec 2026 and said "Build it."; then shaped it in the running app the same day (the endless grid, tying columns always tinted, one set of colours, five columns, stripes, no empty layer) and said "merge it". Then, asked whether every related table should stand on the grid instead of five a side: "add show all tables".

Fixed by the user, 27 Dec 2026:
- Isometric, on a planar grid; relations in the four directions. Professional: only the isometric idea is borrowed from video games, none of their looks.
- A new kind of tab, bound to one table for its whole life, never renamed. Very tall tables scroll, fading at the ends.
- A true block with three faces: name and summary on top, column names left, types right. The grid cuts through the middle of every table.
- After the second version: words on the faces must render correctly; related tables show their columns too; every block stands on the grid; no blue rectangle over a related table; softer edges, and themes, colours and fonts that belong together. PK and FK in different colours, and different arrows for the two kinds of reference. The pointer on a column lights its row as in the app's icon.

## The idea

Jnana's own icon is a block of rows with one row lit. A table on the map is that block, and the column under the pointer is the lit row. The grid is a plane through the middle of every table: lines between tables lie in it, and a tall table's columns move through it, so choosing a relation brings its key column to stand on the plane.

## The look

- **Surfaces:** the app's own card and panel colours on the three faces, lightest on top. Every table has the same colours, the one in the middle too (the user, 27 Dec 2026); its place and size tell it.
- **Stripes:** every other row is a quiet neutral shade of the faces, on every table and round both sides (the user, 27 Dec 2026). The lapis row of a column that ties takes the stripe's place, and the row under the pointer goes over both. In a table that scrolls a stripe belongs to the column's number, so it moves with its column. The lines that count ("4 more", "94 more above") have none.
- **Form:** round corners in the grid's own projection; between two layers a seam as in the icon, lighter than the faces by day and darker by night. One outline round the whole block, and a quiet edge where the plane cuts it.
- **Colour has three meanings:** olive is a primary key, apricot a foreign key, lapis what the user points at or has chosen. A lapis row, a step less bright than the one under the pointer, says that the column ties two tables.
- **Type:** Inter throughout, 12.5 px names and 11.5 px types in medium, on the app's 22 px compact row. The code face is not used: sheared, it looked like italics beside the names.
- **Light:** the lower half of a block is seen through the plane, so it is a little dimmer. The grid passes over its faces, never through its words.
- **Long names** get up to a seventh smaller before they are cut, so `customer_id` is whole on every table.

## Rules

**The grid.** Everything stands on its crossings: the middle and corners of every block, and every bend of every line, are whole cells of 32 by 16 px. The middle table covers 8 by 8 cells, a related one 6 by 6. Places and bends are whole numbers in the code, and a test checks them on both sides, for every number of columns that changes the drawing.

**The plane falls between two layers,** never through one, and a block has exactly as many layers as rows (the user, 27 Dec 2026: an empty one read as a missing column). With an odd number one layer more stands over the plane than hangs under it; a single row stands on the plane.

**Related tables** are drawn by the same code as the middle one. They show up to six columns in the table's own order, the key columns always among them, or five and "4 more" (the user, 27 Dec 2026). The places stand far enough apart that no two of the tallest blocks touch, and the lines run between them. The columns that relate a table to the middle one are solid lapis rows always, chosen or not: the look of the row under the pointer, a step less bright (the user, 27 Dec 2026: a tint wasn't visible). They are the same over the plane and under it, where the grid doesn't cross them. Of a key with more columns than are shown the last line says what is left ("3 more", "1 in the key") and is such a row too. On top: the name, and the key ("customer_id → id").

**Directions mean something.** Tables this one points to stand on the right, tables that point to it on the left. Lines run along the grid from left to right.
- **By a foreign key, out of this table:** apricot, with a solid arrow head.
- **To this table's own key:** olive, with an open arrow head.
- A line ends at a block's outline, so it never runs over words. A chosen one is full and thicker; its colour stays.

**Pointing.** The row under the pointer turns lapis on both faces, and words in the bottom left corner say the column in full ("orders.total numeric(10,2)"), which also helps where a long name is cut.

**Choosing and opening.** A click or Space chooses a related table: its outline turns lapis and thick, its top is tinted, its line is full and thicker, and in the middle table the columns of its key are solid rows too; with nothing chosen none are. A double click or ↵ opens that table's own schema tab, the open one if there is one. The keyboard's focus is an outline too, without the tinted top. The middle never changes, so there is no animation.

**All related tables** stand on the grid, up to 40 (the user, 27 Dec 2026: "add show all tables"; before, five a side).
- **Shares:** 20 places are each side's for certain. What one side doesn't need the other may take, up to 37. With more tables than places, a side's last place says "14 more tables" and opens the list there. When the other side grows past three tables while keys are still being read, the outermost tables of a side with more than 20 can go to that last place; the others stay.
- **Places** are always filled in the same order: the first five near the middle table, each with a line of its own, then outward in rows, the nearest first, by turns above and below. One table more moves none of those that stand.
- **Lines** further out share a trunk, one for the upper half of a side and one for the lower, with a branch for each table or for two or three on the same row. Lines that have parted never meet again and none crosses another, so each can be followed; the chosen one is drawn over the others, full and thicker from end to end.
- **Why 40:** that many fit a pane of 1,150 by 700 at 35%, the furthest out. There only names are drawn, and those over about ten letters are cut; the corner says the whole name.

A table's place is given once and kept: the tables it points to in column order, the others with the table's own schema first, then by how often they are opened, then by name.

**Tall tables.** Up to 20 columns stand in full (the user, 27 Dec 2026; before, 14). With more, 20 are in sight between two lines that count the rest, 22 layers wherever it is scrolled to, and the rest scroll through; nothing else moves. The other tables stand beside the middle one, never over or under it, so their places are the same for every height and none moves while columns are read. The last two before an end with more behind it fade, a chosen key column never does. "94 more above" and "94 more below" name the key columns that are out of sight.
- The wheel scrolls the columns only once the pointer has been moved onto them; the outline and the scroll mark then turn lapis. Elsewhere it moves the map.
- A turn of the wheel stays with what it began on. Columns that reach their end stop there; the next turn, begun at the end, moves the map.
- With the keyboard on the columns ↑ ↓, Page Up and Down, Home and End scroll them; ⌘F or typing finds a column and brings its row into sight. The position is kept while the tab is open.

**The endless grid** (the user, 27 Dec 2026, after the live tab: "The whole tab should be an infinite grid. We should be able to move around the canvas of grid. Even should be able to zoom in and out."). The map fills the tab at any size.
- **Moving:** drag from anywhere, also from a table (under 4 px it is still a click); two fingers or the wheel; the arrow keys and Page Up and Down.
- **Zooming:** pinch, or ⌘ (Ctrl) with the wheel, toward the pointer; ⌘+ and ⌘−, and buttons in the bottom right corner with the zoom between them (a click on it goes to 100%). From 35% to 250%.
- **The way back:** ⌘0 or the last of those buttons shows everything. When no table is in sight, "Back to the table" stands at the top. One can go 4,000 px beyond the outermost table.
- **At first** the table is in the middle, with all of the map where that is readable, never under 75%. Until the user moves it, it follows new tables and a new size; after that a new size keeps the middle where it is. Place and zoom are kept while the tab is open, not after a restart.
- **Far out,** under 65%, only the tables' names are drawn, at a size that can be read, and the corner says the table under the pointer with its key. Every second grid line fades away before the lines turn into a haze.
- **The keyboard:** Tab reaches every table wherever it is, and brings it into sight.
- Nothing glides, so reduced motion changes nothing.
- **Fast by:** laying the map out once. What it shows (`MapTable`) never changes once made; the tab makes another only when columns, keys or neighbours are read again, and the plan is made again only for another table, other columns in sight or another choice. Moving and zooming place and paint: only the tables in sight, only the visible part of grid lines, the sloping words of one colour as one path, each letter read from the font once.

**The list** shows the same content as rows: "Points to", "Pointed to by". It is what "14 more tables" opens. In the map a screen reader gets whole words: the columns in sight with their types, and each related table with its keys.

## Words on the faces

They follow the face, sheared so that upright strokes stay upright. In the second version they broke on the Mac: the text system there gave another number for the same font, and every letter fell back to an upright one on a stair. Now the text system has no part in them. The letters are measured and drawn from the outlines of the Inter file inside Jnana, on every platform alike. Only a word with a letter Inter lacks (Chinese, say) is set level by the text system. The top face's words are always level.

## The tab

- **Opens from:** "Open schema" in a table's menu in the Database panel, "Show schema" in the table tab, the palette. One schema tab for each table and connection. No shortcut yet.
- **Told apart** by its icon (layers) and its name to a screen reader and in the tab list: "orders, schema" beside "orders, rows". The title is the table's name.
- **To the rows and back:** "Show rows" goes to the table's own table tab, "Show schema" comes back. ⌘[ and ⌘] step through tabs as today; phase 33's trail belongs to rows and is not used here.
- **Keys or columns changed:** read again after DDL in Jnana, a reconnect or Refresh, as in phase 33. Places are kept.
- **Table dropped or renamed:** the tab says so, with Look again, and stays bound to that name.
- **After a restart** it comes back with its table, reading only when it is shown.
- **Agents:** `list_tabs` names it a schema tab of `shop.orders`, with no rows, SQL or transaction; table tools refuse it and name the table tab instead. What it shows, agents already have from `describe` and `relations`.

## Hard cases

| Case | What happens |
|---|---|
| Two keys to one table | One table and one line; both key columns are shown, "2 keys" on top |
| Points to itself | An apricot line behind the table, from its right side to its left, the key in words over it. Behind a tall table only its ends show. Its columns are not lapis rows: in the middle table those mean the table chosen, and this line can't be chosen |
| Key of several columns | One line; all its columns are lapis rows, in the middle table when chosen |
| A key to a unique column that is not the primary key | The same olive line; the column itself has no "PK" |
| A column that is both PK and FK | "PK" before its name; its line is still apricot |
| No relations | The table alone, the grid through it |
| Another schema | Named: `audit.logins` |
| Keys still being read, or failed | The columns at once; words say so where the tables would stand |
| A view | Its columns, no lines |

## An honest judgement

**Better** than the ⌥↵ menu and a flat list: both directions at once, with columns and types; and fixed places may be remembered, which rows in a list are not.
**Worse:** sloping words read slower than level ones; the lower half is dimmer by design; names over about 12 letters are cut on related tables; ten tables take ten times a list's room, and past ten it is a list with a picture beside it.

**How the user can tell, in the mock:**
1. On *orders*: say what it points to and through which column, without clicking.
2. On *products*, look away, then point to where `suppliers` stood.
3. On the 200 columns: click `cost_centres`, then `employees`. Does the moving column explain itself?

If 1 and 2 don't clearly beat the list, keep the list and drop the map.

## Left out

The whole schema at once; editing the schema; row counts; all columns of related tables; turning the view; pictures to export.

## Settled for the build

The user's word is "Build it."; the rest are defaults they can still change.

1. **The map is the first view,** as on the board they saw; the list is one click away. The designer would rather start with the list.
2. **Every related table on the grid,** up to 40; past that one place a side for the rest, which opens the list. (Built with five a side; changed by the user, 27 Dec 2026.)
3. **One click chooses, two open.**
4. **A related table opens in its own schema tab.**
5. **Column names stay left-aligned.** The user asked how right-aligned would look; both can be shown side by side.

## How it is built

Two parts, built side by side against this contract.

**Part A: the tab's content,** new crate `crates/schema` (`jnana-schema`; depends on `jnana-ui`, `jnana-connections`, `jnana-db`; never on `query` or `app`). It reads, arranges and draws one table's schema, and tells the window what the user wants to open.

```rust
pub struct SchemaTab { /* … */ }                       // Render, Focusable, EventEmitter<SchemaTabEvent>
pub enum SchemaTabEvent {
    OpenSchema { schema: SharedString, name: SharedString },  // a related table's own schema tab
    ShowRows,                                                 // this table's table tab
}
impl SchemaTab {
    pub fn new(connection: Uuid, schema: SharedString, name: SharedString, window: &mut Window, cx: &mut Context<Self>) -> Self;
    pub fn connection(&self) -> Uuid;
    pub fn schema(&self) -> &SharedString;
    pub fn name(&self) -> &SharedString;
    pub fn title(&self) -> SharedString;               // "orders"
    pub fn full_title(&self) -> SharedString;          // "orders, schema"
    pub fn refresh(&mut self, cx: &mut Context<Self>); // the window's Refresh
}
```

- Creating the tab reads nothing: the first draw does, so a restored tab in the back is free.
- Keys come from `ForeignKeys` (`out_of`, `into`, `want_all`), columns from the metadata session. Never one round trip for each related table where one read serves all, and never on the user's own session.
- The columns stand as soon as they are known. Keys being read, keys that failed, a dropped table and a lost connection each say so in words; a failure is never shown as "no relations".
- Reading is Jnana's own work: nothing is written to the user's History, as for the panel's reads.

**Part B: the tab in the window,** `crates/app`, `crates/explorer`, `crates/ui/src/tab_line.rs`: `BarTab::Schema`, `TabKind::Schema`, one tab for each table and connection, every entry point of the board, no renaming, closing and reopening, back and forward, dragging, the tab list, restore (`SavedTab::Schema`), Close connection, `list_tabs` and the tools' refusals, `docs/AGENTS.md`.

**Tests,** headless at screen level. A: each hard case; a failed read; thirty tables on a side, and more than there are places for; the list and the map hold the same relations; choosing and opening; nothing read before the first draw. B: each entry point opens one tab and the second time the same one; Rename is off; restore; ⌘⇧T; an agent sees the tab and is refused with the table tab's name.

**Then** the app on PostgreSQL, MariaDB and Oracle: both directions, another schema, a table that points to itself, a two-column key, 200 columns, a table dropped while its tab is open.
