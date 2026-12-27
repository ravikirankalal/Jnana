# Phase 34: a table's schema on an isometric grid (an experiment)

Only a mock: board `schema-map` (`crates/mocks/src/schema_map.rs`), to be handled in the Mocks window (debug build, palette "Show mocks"). This is its second version. No tickets until the user says whether it works.

Fixed by the user, 27 Dec 2026: isometric, on a planar grid; relations in the four directions. Professional: only the isometric idea is borrowed from video games, none of their looks. A new kind of tab, bound to one table for its whole life, never renamed. Very tall tables scroll, fading at the ends.
After handling the first version ("going in the right direction, but not correct"): a true block with three faces, the name and a summary on top, column names on the left, types on the right; and the grid cuts through the middle of every table instead of lying under it.

## The idea

The grid is a plane through the middle of every table, not a floor. Lines between tables lie in it and meet each table at its middle. A tall table's columns move through the plane, so choosing a relation brings its key column to the very place its line arrives.

## Rules

**Three faces, three jobs.** Top: the name, and "8 columns, 5 relations". Left: column names. Right: types. A column is one layer round the corner, so its name and type meet at the front edge. Related tables are blocks of the same make, lower: name and key ("customer_id → id") on top, their own key column and its type on the sides, at the plane.

**The plane.** Half of every block stands over it, half hangs under it. The upper half covers the grid; the lower half is seen through the plane: a thin wash dims it and the grid's lines pass over it. A layer the plane cuts keeps its words whole, over the grid.

**Directions mean something.** Tables this one points to stand on the right, tables that point to it on the left, two directions each. Lines run along the grid only, from left to right, and end in an arrow; tables on one side share the first stretch, as they aim at the same middle.

**Which column?** Three answers, from quiet to plain. At rest: PK and FK before the name, and the key in words on the related table. Chosen: the column's layer stands out on both faces, and the accent runs from the line along the plane to the front edge and up or down that edge to the layer. In a tall table the layer itself moves to the plane.

**More than four.** Each side has five places, always filled in the same order. With more, the fifth says "37 more tables" and opens the list at that side. A table's place is given once and kept: the tables it points to in column order, the others by how often they are opened, then by name. A new relation takes the next free place or joins the rest; a dropped one leaves its place empty.

**Tall tables.** Up to 15 columns stand in full. With more, 13 are in sight, the seventh in the plane, and the rest scroll through; nothing else moves. The last two before an end with more behind it fade, the rest keep full contrast, and so does a chosen key column. "80 more above" and "107 more below" name the key columns that are out of sight. The first and last six columns can't reach the plane, since the block stays full: there the accent leads to them.
- The wheel scrolls the columns only once the pointer has been moved onto them; the outline and the scroll mark then turn to the accent. Elsewhere it moves the view.
- ↑ ↓, Page Up and Down, Home and End scroll; ⌘F or typing finds a column. The position is kept while the tab is open.

**Choosing and opening.** A click or Space chooses a related table; a double click or ↵ opens that table's own schema tab, the open one if there is one. The middle never changes, so there is no animation, and reduced motion changes nothing.

**The list** shows the same content as rows: "Points to", "Pointed to by". It is what "37 more tables" opens, and what a tab too narrow for the map (under about 750 px) shows instead. In the map a screen reader gets whole words: the columns in sight with their types, and each related table with its keys.

## Words on the faces

Four ways were weighed, at the grid's size (12 px names, 11 px types) and the 2:1 slope:

| Way | Verdict |
|---|---|
| Letter outlines painted as sheared paths | **Chosen.** A true shear: strokes stay upright, the line follows the face, sharp at any scale. Needs the outlines of the embedded fonts, so `ttf-parser` becomes a direct dependency (gpui builds that version already). A little lighter than the system's letters, so the medium weight is used |
| Letters set upright along the slope (`paint_glyph`) | Each letter steps down by half its width, about 3 px in 12: words read as stairs. Kept only for letters the embedded fonts lack |
| Sheared SVG text | The same look, but GPUI's SVG text finds only the system's fonts and two fixed file names, reads all system fonts at first use, and is drawn at one size and scaled |
| Level words on the faces | Each word is the easiest to read, but a 90 px name leaves its layer by 22 px at either end and crosses two lines. **On the board beside the first**, for the user's eyes |

The top face's words are level, on purpose: it is large enough, and a name lying flat reads worse. None of this has been seen by its author: it was judged by numbers, so the board decides.

## Checked by numbers

For five tables a side, with one or two keys each: no block covers another's words, on either half; no line is hidden by a table that isn't its own; a line crosses a related table's words only where it arrives at a table with two keys, over the second one. Under the plane, the lines to the lower right and lower left pass over the first three layers there: types on the right, names on the left. That can't be avoided: whatever lies in front on the plane lies over the lower half. A line to a table behind goes out of sight at the block's edge, and its arrow stands there.

## The tab

- **Opens from** (proposals): "Open schema" in a table's menu in the Database panel, "Show schema" in the table tab, the palette. One schema tab for each table and connection. No shortcut yet.
- **Told apart** by its icon (layers) and its name to a screen reader and in the tab list: "orders, schema" beside "orders, rows". The title is the table's name.
- **To the rows and back:** "Show rows" goes to the table's own table tab, "Show schema" comes back. ⌘[ and ⌘] step through tabs as today; phase 33's trail belongs to rows and is not used here.
- **Keys or columns changed:** read again after DDL in Jnana, a reconnect or Refresh, as in phase 33. Places are kept.
- **Table dropped or renamed:** the tab says so, with Look again, and stays bound to that name.
- **After a restart** it comes back with its table, reading only when it is shown.
- **Agents:** `list_tabs` would name it a schema tab of `shop.orders`, with no rows, SQL or transaction; table tools refuse it and name the table tab instead. What it shows, agents already have from `describe` and `relations`.

## Hard cases

| Case | What happens |
|---|---|
| Two keys to one table | One table and one line; a layer for each of its key columns, "2 keys" on top |
| Points to itself | A line behind the table, from its right side to its left, the key in words over it |
| Key of several columns | One line; all its columns stand out when chosen |
| No relations | The table alone, the grid through it |
| Another schema | Named: `audit.logins` |
| Keys still being read, or failed | The columns at once; words say so where the tables would stand |
| A view | Its columns, no lines |

## An honest judgement

**Better** than the ⌥↵ menu and a flat list: both directions at once, with columns and types; and fixed places may be remembered, which rows in a list are not.
**Worse:** sloping words read slower than level ones, and there are more of them than in the first version; the lower half is dimmer by design; names over about 14 letters are cut; ten tables take ten times a list's room, and past ten it is a list with a picture beside it. It says nothing the list doesn't.

**How the user can tell, in the mock:**
1. On *orders*: say what it points to and through which column, without clicking. Is that quicker than the list beside it?
2. Read five columns and their types on *suppliers*, both ways. Which is quicker?
3. On *products*, look away, then point to where `suppliers` stood.
4. On the 200 columns: click `cost_centres`, then `employees`. Does the column moving to the line explain itself?

If 1 and 3 don't clearly win, keep the list and drop the map.

## Left out

The whole schema at once; editing the schema; row counts; the other columns of related tables; zoom and turning the view; pictures to export.

## For the user to choose

1. **Is it worth building?** If unsure: the tab with the list first, and the map as its second view (recommended).
2. **Words on the faces:** following the face (recommended, unless question 2 above says otherwise), or level.
3. **More than ten tables:** one place for the rest, with the list (recommended), or a map several screens wide to move around in.
4. **One click chooses, two open** (recommended, as in the Database panel), or one click opens.
5. **Tabs:** opening a related table opens its own tab (recommended: a tab stays what its title says), or a small preview of its columns in place.
