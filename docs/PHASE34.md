# Phase 34: a table's schema on an isometric grid (an experiment)

Only a mock: board `schema-map` (`crates/mocks/src/schema_map.rs`), to be handled in the Mocks window (debug build, palette "Show mocks"). No tickets until the user says whether it works.

Fixed by the user, 27 Dec 2026: isometric, on a planar grid; the table in the middle with its columns and types as a stack of layers; relations in the four directions. Professional: only the isometric idea is borrowed from video games, none of their looks. A new kind of tab, bound to one table for its whole life, never renamed. The columns of a very tall table scroll, fading at the ends.

## The idea

The block's near corner is cut off, so that one face is turned straight to the reader. Text can't be slanted in GPUI, and it needn't be: columns read as a plain list, at the grid's text size, on a block that is still drawn true.

## Rules

**Directions mean something.** Tables this one points to stand on the right, tables that point to it on the left, two directions each. Every line runs from left to right, starts at its key column's layer, follows the grid and ends in an arrow. Each related table says its key in words (`customer_id → id`), so no line and no colour has to be decoded.

**More than four.** Each side has five places, always filled in the same order. With more, the fifth says "37 more tables" and opens the list at that side. The picture is the same for 12, 41 or 200 relations; only the number changes. I dropped two other answers: drawing all of them (41 readable names need about four screens) and pages (a table would have no fixed place).
- A table's place is given once, for each table looked at, and kept. The first time: the tables it points to in column order, the others by how often they are opened, then by name. A new relation takes the next free place or joins the rest; a dropped one leaves its place empty.

**Nothing hides a line or a name.** No table stands straight behind the stack. Related tables are low: a name and up to two keys ("2 more keys" from three on). Worked out from the numbers for one to five tables a side: no line is covered and none cross; below a table with two keys, the next one loses a sliver of one corner.

**Tall tables.** Up to 16 columns stand in full. With more, 12 are in sight and the rest scroll through the same height; the grid, the related tables and their lines stay where they are.
- The last two layers before an end with more behind it fade; the rest keep full contrast, and so does a chosen key column. Words above and below say how many more there are.
- A key column out of sight: its line goes, dashed, to those words, which name the column ("180 more below, reviewer_id"). Keeping key columns pinned was the other way. It would break the table's own order, and a table with 30 keys would show nothing else.
- Choosing a related table brings its key column to the middle.
- The wheel scrolls the columns only once the pointer has been moved onto them; the outline and the scroll mark then turn to the accent. A page scrolling under a still pointer keeps scrolling. Elsewhere the wheel moves the view.
- ↑ ↓, Page Up and Down, Home and End scroll; ⌘F or typing finds a column. The position is kept while the tab is open.

**Choosing and opening.** A click or Space chooses a related table: its line and key columns stand out, and the key is written under the map. A double click or ↵ opens that table's own schema tab, the open one if there is one. The middle never changes, so nothing has to move: there is no animation at all, and reduced motion changes nothing.

**Colour.** Three shades of the background tell the faces apart, in both themes; the accent is only for what is chosen. In and out are told by side, arrow and words.

**The list.** The tab's list shows the same content as rows: "Points to", "Pointed to by". It is what "37 more tables" opens, and what a tab too narrow for the map (under about 700 px) shows instead. In the map itself a screen reader gets the columns in sight and each related table with its keys.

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
| Two keys to one table | One table, a line and a layer for each key |
| Points to itself | A line round the front of the stack, the key in words beside it |
| Key of several columns | One line, from the first column; all of them stand out when chosen |
| No relations | The stack alone on the grid |
| Another schema | Named: `audit.logins` |
| Keys still being read, or failed | The columns at once; words say so where the tables would stand |
| A view | Its columns, no lines |

## An honest judgement

**Better** than the ⌥↵ menu and a flat list: which column leads where is seen at once, both directions together, with the types; and fixed places may be remembered, which rows in a list are not.
**Worse:** it takes ten times a list's room for ten tables; names over about 18 letters are cut; past ten tables it is a list with a picture beside it; a list can be searched and copied. It says nothing the list doesn't. A wide table with few relations gains least.

**How the user can tell, in the mock:**
1. On *orders*: say what it points to and through which column, without clicking. Is that quicker than reading the list beside it?
2. On *products*, look away, then point to where `suppliers` stood.
3. On *customers*: is "37 more tables" an answer, or an excuse?
4. On the 200 columns: does the wheel do what the hand expected, both on the stack and off it?

If 1 and 2 don't clearly win, keep the list and drop the map. My guess is that it earns its place for tables with three to ten relations, and not beyond.

## Left out

The whole schema at once; editing the schema; row counts; types of the related tables' columns; zoom and turning the view; pictures to export.

## For the user to choose

1. **Is it worth building?** Decide after handling it. If unsure: build the tab with the list first, and the map as its second view (recommended).
2. **More than ten tables:** one place for the rest, with the list (recommended), or a map several screens wide to move around in.
3. **One click chooses, two open** (recommended, as in the Database panel), or one click opens.
4. **Tabs:** opening a related table opens its own tab (recommended: a tab stays what its title says). The other way is a small preview of that table's columns in place, without a tab: worth trying if tabs pile up.
