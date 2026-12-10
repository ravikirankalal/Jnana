# Jnana — design plan

Jnana (ज्ञान, "knowledge") is a desktop SQL client for PostgreSQL, MySQL and
Oracle. This plan follows GPUI Kit's normative Design Guides
(`.claude/skills/gpui-kit-design-guides`); where this file and the guides
disagree, the guides win.

## The task

| Question | Answer |
|---|---|
| Primary task | Write SQL against a live connection and read what came back |
| Objects | Connections → schemas → tables/views → columns; query tabs; result sets; activity |
| Always-available actions | Run (statement at cursor / selection / script), Cancel, switch connection, new tab |
| Information needed to decide | Which server and session you are on, transaction state, what exactly ran, how long it took, how many rows, whether rows were cut off |
| States | No connections (first run) · connecting · connected · connection failed · running · cancelled · error · empty result · truncated result · offline (server closed the session) |
| Keyboard path | `Ctrl/⌘+Enter` run at cursor · `Ctrl/⌘+Shift+Enter` run script · `Esc` while running cancels · `Ctrl/⌘+T` new query tab · `Ctrl/⌘+W` close query tab · `Ctrl/⌘+N` new connection · `Ctrl/⌘+K` command palette (find a table, file, tab or action) · `⌘Y` (`Ctrl+H` on Windows and Linux) Recent queries, the palette's `!` scope · `` Ctrl+` `` new terminal · `Ctrl/⌘+B` toggle sidebar · `Ctrl/⌘+J` toggle Activity. Result history has no shortcut |

## Transparency is the product

Legacy clients hide what they do. Jnana shows it, quietly:

1. **Activity log**: every statement sent to a server, by you *or by Jnana*
   (schema browsing, session probes, cancel requests), with origin, duration,
   row count or error. Nothing runs off the record.
2. **Result header**: the exact statement that produced the grid, the server
   time, the row count, and an explicit note when the row limit stopped the
   fetch ("Stopped at 10,000 rows — server told to cancel the rest").
3. **Column headers carry the server's type name** (`int8`, `VARCHAR2`,
   `DECIMAL(12,2)`), so you never guess how a value was typed.
4. **NULL is visibly different from an empty string.**
5. **Estimates are labelled as estimates** (`≈ 50k rows` from planner stats).
6. **Status bar names the session**: server version, database, user, backend
   pid / SID, and transaction state.
7. **Errors are shown verbatim** with SQLSTATE / ORA code, detail and hint.

## Tokens

The palette borrows from manuscript pigments — the materials knowledge was
written in — instead of a generic SaaS blue. Each pigment has a job.

| Token | Light | Dark | Role |
|---|---|---|---|
| Paper (background) | `#F7F7F4` | `#17191E` | main surface |
| Ink (foreground) | `#1E222B` | `#E4E2DC` | body text |
| Lapis (primary) | `#2D56C8` | `#7D9BF0` | default commit, selection, focus ring |
| Verdigris | `#2E8070` | `#6CC3A9` | strings · success |
| Ochre | `#A86A12` | `#E0AE5C` | numbers · warning · open transaction |
| Madder | `#B3362F` | `#F07C72` | danger · errors |
| Lamp-black wash (muted) | `#ECECE7` | `#21242B` | sidebar, gutters, secondary surfaces |

Syntax highlighting uses the same pigments: keywords lapis, strings
verdigris, numbers ochre, comments muted ink italic, functions ink
semibold. Engine identity uses a neutral badge; status uses icon + text, never
color alone.

**Type**: Inter for chrome and JetBrains Mono for SQL, result cells,
identifiers and timings, both embedded in the app (`crates/ui/assets/fonts`,
SIL Open Font License) and set in the theme, so every platform matches the
approved mockups. The theme's base size is 15px (`font.size`), so `text_sm`
is the mockups' 13px chrome text and `text_xs` their 11px meta text. Scale from the
kit (`text_xs`…`text_lg`); no ad-hoc sizes.

**Geometry**: theme radius tiers only, medium density for chrome, compact
(`small`) for the result grid, schema tree and activity table. Spacing from the
kit's rem scale. No raw `px()` except documented hairlines.

Documented terminal hairlines and sizes (phase 6, decision 16):
- the psql header rule, a 1px bottom border under a result's headings, as wide as the table (the rule row itself takes no height);
- the mysql `+---+` and SQL*Plus dash rows, drawn at half the line height;
- the gutter's transaction rail and status dot.

Documented tab-strip sizes (phase 6, decision 17):
- **The active tab's line** (`jnana_ui::ACTIVE_TAB_LINE`, 2px) on both the documents tab bar and the connection strip:
  - It lies on the bar's 1px bottom hairline under the selected tab.
  - Both lines take the front connection's environment: `danger` on Production, `warning` on Staging, `primary` otherwise, and `muted_foreground` in an inactive window.
  - There is no window-wide Production rule; the title bar keeps its plain 1px hairline.
- **The connection strip** sits 1px lower, on the title bar's hairline row, so the line meets that hairline flush.
- **`jnana_ui::TAB_HEIGHT`** (32px) is the kit's fixed `TabVariant::Tab` height.
- **Tab labels are 12px** (`jnana_ui::TAB_LABEL_SIZE`, 0.8rem) in both strips: connection, query, terminal and Result history tabs (canvas 7.13). The environment word and notes on connection tabs stay at text_xs.
  - The kit's Tab forces text_sm, so labels are children (`jnana_ui::tab_label`, with the tab's `aria_label`); the overflow menu is ours (`jnana_ui::tab_overflow_menu`), the kit's look, listing the names.
- **The Preferences gear** sits at the right end of the connection strip in the title bar (canvas 7.13), as on the first-run title bar.
  - At least 96px of empty bar stays before it for dragging the window.
  - The tabs, the overflow chevron and "+" shrink or scroll before the gear moves; the query-tab row ends with the Table details toggle only.

## Icons

One family: Lucide, the set GPUI Kit's components already draw. Code names the
concept, not the glyph (`jnana_ui::AppIcon`), so a concept looks the same on
every surface and no glyph means two things. The table lists every `AppIcon`
(65 in `crates/ui/src/icons.rs`); a new concept gets a row here and a variant
there, together.

| Concept | Icon | Where |
|---|---|---|
| Jnana | the brand mark, the found-row stack, drawn by `jnana_ui::BrandMark` (see [Brand mark and loading animation](#brand-mark-and-loading-animation)) | title bar, splash, first run, no connection, About |
| Schema | `folder` / `folder-open` when expanded | tree |
| Table | `table` | tree, palette |
| View | `view` (an eye in an open frame) | tree, palette |
| Materialized view | own glyph: the eye in a table's closed frame | tree, palette |
| Primary key | `key-round` | tree column |
| Run statement | `play` | query-tab row, palette |
| Run script | `file-play` | palette |
| Cancel · stopped at the row limit | `circle-stop` | query-tab row, running receipt, result receipt |
| Cancel the file run | `jnana-stop` (a filled square) | the Run file button while it runs |
| Explain · plan | `list-tree` | query-tab row, palette |
| Export | `download` | result receipt |
| Recent queries (query history) | `rotate-ccw-clock` | palette (⌘K `!` scope), query tab, the terminal's ⌃R search |
| Result history (the results a query kept) | `layers` | Result history tab, "Show result history" (query tab menu, receipt, terminal block, Recent queries row) |
| Search (everything) | `search` | palette, query tab, find, the terminal's settings sheet |
| Filter (this list) | `list-filter` | tree filter |
| Pin column · pinned column | `pin` | result column header (always on a pinned column, on hover otherwise) |
| Add to favorites · favorite | `star` / `star-fill` on a favorite | tree row (always on a favorite, on hover otherwise), Favorites folder, palette |
| New · add | `plus` | connection tabs (open a connection), query tabs, palette |
| Close | `x` | connection tab, query tab, palette |
| Preferences (the app's) | `settings` | query-tab row, palette |
| One surface's own settings | `settings-2` | the terminal's settings sheet, palette |
| Reset to defaults | `undo-2` | the terminal's settings sheet, palette |
| Terminal | `square-terminal` | a terminal's tab, palette, Result history (a run from a terminal) |
| Query tab | `file-code` | query tab, palette |
| Scratch file | `notebook-pen` | a connection's scratch tab (first in its strip), the palette's Scratch files in `/`, "Open in shop scratch" for a recent query with no file |
| Switch to light theme | `sun` | palette action (shown in the dark theme) |
| Switch to dark theme | `moon` | palette action (shown in the light theme) |
| Success | `circle-check` | messages, connection test, statement outcome, history |
| Warning | `triangle-alert` | open transaction |
| Error | `circle-x` | messages, activity, history, status bar, connection status |
| Info | `info` | messages |
| Working | the kit's `Spinner` | connecting, running tab, test |
| Copy · just copied | `copy` · `check` | copy commands, inspector, Result history |
| Insert at the cursor | `corner-down-left` | inspector column rows |
| Raw text view | `braces` | query tab, palette |
| Reconnect | `refresh-cw` | a failed, dropped or closed connection |
| A connection waiting for a click | `jnana-power` | the Restore card |
| Sidebar · Inspector · Output panel · Dock right | `panel-left` · `panel-right` · `panel-bottom` · `columns-2` | window toggles, palette |
| Activity | `activity` | palette |
| Maximize · restore | `maximize-2` · `minimize-2` | panes, Result history |
| Back · forward through tabs visited | `chevron-left` · `chevron-right` | title bar, palette |
| Format SQL · word wrap · find in the editor | `list-indent-increase` · `text-wrap` · `text-search` | editor toolbar, palette |
| More commands for a region | `ellipsis` | query tab, Scripts, terminal |
| Group and sort | `arrow-down-wide-narrow` | the sidebar's Group and sort menu, Result history |
| Database view · Scripts view · script file | `database` · `file-text` | sidebar rail, palette |
| Refresh · refreshing | `rotate-cw` · `loader-circle` | sidebar views, schemas, folders; the arc that spins |
| Read-only | `lock` | Result history tab |
| Open in a tab of its own | `square-arrow-out-up-right` | Result history (a run's SQL in a new query tab) |
| Where a query ran from: the palette | `command` | Result history |
| Disclosure open · closed | `chevron-down` · `chevron-right` | Result history rows |
| Results not kept (Keep results off) | `eye-off` | Result history |
| A statement that writes | `pencil` | Result history |

Rules:

* Icons supplement a label; only well-known symbols stand alone (add, close,
  preferences), and those carry a tooltip or an accessible name.
* Structural icons are muted ink at the kit's icon sizes (`xsmall` in dense
  status text, `small` in rows and buttons). Colour is spent only on status,
  and status always has text beside it.
* A row whose neighbours have icons keeps an empty slot, so names share a spine.
* Left as text on purpose: menus, output tabs, document tabs, column headers,
  the status bar's session segments, Preferences, and the engine (PG / MY / OR
  badge: vendor logos are trademarks, and an invented pictogram would have to
  be learned).
* A glyph Lucide lacks is drawn on its 24-unit grid with a 2-unit round
  stroke, no fill and `currentColor`, and named `jnana-*`.

## Brand mark and loading animation

The brand kit lives in `brand/` (guide: `brand/guide.html` and
`brand/BRAND.md`; every file is generated by `brand/source/build.py`).

**The mark.** Three rows of a table stacked into an isometric cube; the middle
row stops at half its length and the part the query found is lit in lapis.
Fixed geometry: exact 30° isometric, rows 0.30 of the cube's height, gaps 0.05,
seams 6/208 of the height as real gaps. One drawing at every size; it is never
redrawn, thinned or re-proportioned for small sizes. Colours are the theme's
ink and lapis: `#1E222B` / `#2D56C8` light, `#E4E2DC` / `#7D9BF0` dark.
Files: `brand/logo/jnana-mark.svg`, `-dark.svg`, `-mono.svg` (`currentColor`).

**The loading animation.** The found part travels around the cube: the middle
row is a band around the cube's four sides, and its lit part moves along it
from the left edge, across the front corner and out behind the right side,
then comes back round. Nothing else moves.

| Property | Value |
|---|---|
| Band | The middle row, 4 face-widths around; the two front faces (0–2) are visible |
| Lit part | 1.5 face-widths long, the length the static mark shows |
| Motion | Constant speed, one turn per 2 s, linear, loops forever |
| Rest pose | Frame 0 is the static mark (lit tail at band position 0.5); the loop starts and stops there |
| Seams | Every ink/lit boundary keeps the mark's seam; a piece narrower than 1.2 seams is not drawn |
| Off screen | For about one eighth of a turn the lit part is behind the cube and no lapis shows; that is intended |
| Reduced motion | Show the static mark, not the animation (the SVG does this itself) |

Where the mark is used (`jnana_ui::BrandMark`, theme ink and primary): the
title bar's left end above the rail, 18 px, opening About; the first-run
screen, 56 px above the heading; "No connection open", 36 px above the
heading; Preferences › About, 48 px at the top. Not in empty query tabs,
results, menus, dialogs or the status bar.

**Splash.** When opening takes longer than 200 ms, the window shows the
loading mark, the name and the version until the workspace is ready, at least
600 ms, then fades out in 150 ms (`crates/app/src/startup.rs`). `JNANA_NO_SPLASH=1`
turns it off; the screenshot harness sets it so runs are deterministic.

Where the loading animation is used: app-level waits that have no other progress to show, such as
the startup splash and the first connection of a session, shown at 32 to 96
px, centred, with a plain text label under it ("Connecting to shop…"). Inline
and row-level waits (running tab, connection test, a running statement) keep
the kit's `Spinner`. Never show both at once.

Files in `brand/motion/`:

| File | Use |
|---|---|
| `jnana-loading.svg` | Web and docs: follows the viewer's light/dark theme, stops for reduced motion |
| `jnana-loading-light.svg`, `-dark.svg` | Fixed theme |
| `jnana-loading-light.png`, `-dark.png` | Animated PNG with transparency, 256 px, 60 frames |
| `jnana-loading-light.gif`, `-dark.gif` | Where only GIF works; 128 px on the theme background |
| `jnana-loading-poses-*.png` | Six key poses for reference |

To build it in the app (GPUI), draw the mark's faces as paths and animate only
the middle row: for time `t`, the lit part's tail is at band position
`0.5 + 4 · (t mod 2 s) / 2 s`; clip the interval `[tail, tail + 1.5]`
(wrapping at 4) to the visible faces `[0, 1]` (front-left, `x = s`) and
`[1, 2]` (front-right, `y = 2 − s`), and inset every piece by half a seam.
`brand/source/motion.py` is the reference implementation.

![Loading animation key poses, light](../brand/motion/jnana-loading-poses-light.png)

## Layout

Sidebar workspace + document tabs (a "document workspace" shell).

```
┌ TitleBar: ● ● ● [● shop PG ×][⊗ legacy MY][● hr OR] +       (drag space) ┐
├ Sidebar ───────┬ Query 1 │ orders │ +           [Run ⌘↵] [Explain▾] [Cancel] ⚙ ┤
│ Filter tables  │ ┌ Editor (SQL, line numbers) ──────────────────────────┐ │
│ ▾ public       │ │ SELECT * FROM orders WHERE status = 'paid'           │ │
│   customers    │ └──────────────────────────────────────────────────────┘ │
│   orders       │ ═════════════ resize handle ═════════════════════════════│
│                │ Results │ Messages │ Activity       1,000 rows  12.4 ms   │
│                │ ┌ DataTable (virtualised, typed headers) ───────────────┐ │
│                │ │ id int8 │ status text │ total numeric │ placed_at ... │ │
│                │ └───────────────────────────────────────────────────────┘ │
├────────────────┴───────────────────────────────────────────────────────────┤
│ StatusBar: PostgreSQL 16.4 │ shop │ postgres │ pid 4123 │ Auto-commit      │
└────────────────────────────────────────────────────────────────────────────┘
```

* Title bar: only the open connections, one segmented tab each (status
  indicator, name, engine badge, close), then `+`. The rest of the bar is
  empty and drags the window. `+` lists the saved connections that are not
  open, then New connection…; picking one opens its tab with one empty query
  tab. A tab's context menu has Reconnect (when lost or failed), Edit
  connection… and Close connection. Closing a connection ends its session and
  its query tabs; it asks first only when one of them is running or the
  session has a transaction open. Tabs share the bar up to 15 rem each and
  truncate their names; below 8 rem the strip scrolls and gets an overflow
  menu; narrow tabs show the close button only on the tab in front. Failed and
  lost read from the indicator's shape, with the words in the tooltip and the
  sidebar and status bar. The brand mark heads the title bar's left end, above the
  rail (it opens About); no search box: `⌘K` opens the palette, which also
  lists the saved connections.
* Each connection keeps its own query tabs and remembers which is in front;
  the query `+` and `Ctrl/⌘+T` add one to the connection in front, `Ctrl/⌘+W`
  closes the query tab in front. Opening SQL from the tree, the palette or
  history targets the connection it came from, opening its tab if needed.
* The sidebar is the schema tree of the connection in front; with none open
  it points at `+` and `⌘K`, and the main area offers Open connection ▾ and
  New connection…. Startup opens the first saved connection, as before; open
  tabs are not restored.
* Sidebar: min 200, default 260, max 420; collapsible (`Ctrl/⌘+B`).
* Editor / results split: vertical resizable, editor default 40%.
* Everything aligns to one leading spine per region; numbers right-aligned.
* Only the grid and tree scroll; the window never scrolls.
* Pinned result columns come first, in the order they were pinned, and stay at
  the grid's left edge (the table's fixed columns, with its edge line after
  them) while the rest scroll. Pin or unpin from the column header's pin
  button or menu, the cell menu, or `Ctrl/⌘+Shift+P` on the selected cell;
  unpinning puts a column back where the server sent it. Pins are remembered
  per connection and table for a plain one-table SELECT, else per set of
  column names, in `column-pins.json` in the settings directory. Copy and
  export keep the server's column order.
* Favorite tables: "Favorites" is the first folder of the schema tree, above
  the schemas, while the active connection has favorites; it opens when it
  first appears and otherwise collapses and filters like a schema folder. Its
  children are the favorites in the order they were added, each the same row
  as under its schema (schema after the name, muted, when the tree has several
  schemas) with the same actions, menu and keys; it expands to its columns on
  its own, from the columns its schema row also uses. Star or unstar from the
  row's star (always on a favorite, on hover otherwise), its menu, or
  `Ctrl/⌘+D` on the selected row. An object the loaded schema lacks stays
  listed, muted, "Not found in this connection", with nothing to open.
  The front table tab of a favorite selects its row under Favorites (opening
  the folder); a tab opened from the schema's row keeps that row selected,
  and unstarring moves the selection back to the schema's row.
  Favorites are kept per connection profile, schema and name in
  `favorites.json` in the settings directory.

## Principles

1. **Transparent agency** (the core philosophy; judge every agent feature
   and fix against it). Everything an agent does happens in plain sight and
   is told truthfully, both ways:
   - The user sees each agent action where it happens (its tab, terminal or
     grid, its strip, Activity), with the SQL actually sent, who ran it and
     why: agent-marked blocks, the approval card's dry run, `ran_as`.
   - Nothing runs behind the user's back or behind an open prompt, and an
     agent never applies what the user is asked to decide (Review, Run it,
     Run anyway, a typed name): the approval cards, a run that stops at a
     blocking confirmation, `user_prompt_open`.
   - The agent is told exactly what happened: no silent or empty answer, no
     "success" for something that failed, didn't run, or still waits for the
     user; what didn't run is listed as `not_run`.
   - The user can always see, stop or take back what an agent is doing: the
     agent strip, Release, the Commit bar, the dry run rolled back first.

   The mechanics are in HLD §2 and D16, D17, D21 and D23, and in
   `docs/AGENTS.md`.
2. **One focal point per surface** — the editor while writing, the grid after
   running. Chrome stays neutral.
3. **Say what happened, exactly** — timings in ms, real counts, server
   messages verbatim. No "Success!" toasts; the grid itself is the success.
4. **Fast is a feature** — rows stream in, the UI thread never waits on the
   network, only visible rows render, a cut-off fetch tells the server to stop.
5. **Keyboard first, pointer friendly** — every command is an Action with a
   binding, shown in menus/tooltips.
6. **Native, not web** — default cursor on buttons, real menus, resizable
   panes, no hover-only actions.

## Review against generic defaults

* First draft used a near-black background with a single electric-blue
  accent — the stock "dev tool" look. Replaced with pigment tokens whose
  hues each carry a meaning (lapis = commit/selection, ochre = numbers and
  open transactions, madder = errors).
* Dropped a planned dashboard-style "connection cards" home screen: the task
  is writing SQL, so the empty state is an editor plus a single "Add
  connection…" call to action.
* Dropped middle-dot meta strings in the status bar in favour of separate,
  divided segments.

## Connection tab bar

The connection tabs answer one question at a glance: *which database am I on,
and does it matter?* Running a statement on the wrong database is the costliest
mistake a SQL client allows, so the bar spends its colour only there.

- **Environment is a property of the connection** (None, Production, Staging,
  Development, Local), chosen in the connection dialog.
- **Production** carries the word "Production" in the danger colour on its tab, and while
  it is in front a 2 px danger rule runs across the whole window under the title
  bar — the one bold element. **Staging** carries a warning tag. Development and
  Local stay neutral.
- **State on every tab**: a filled dot when connected, a ring when
  disconnected, a spinner while connecting, the error mark when it failed or
  the server dropped it; the words (and the error's first line) are in the
  tooltip. A tab that is down shows a Reconnect button next to its close
  button; the tab's menu offers Reconnect in any state and Disconnect while
  connected.
- **One tab style for the whole app**: connection tabs, query tabs and the
  Results / Messages / Activity / Plan tabs all use GPUI Kit's standard tab,
  each with its close button where a tab can be closed. No segmented toggles
  anywhere: small sets of choices in forms (engine, environment, connect with,
  appearance) are radio groups. The engine and target are in the tab's
  tooltip, not on it.
- **Same metrics in every row**: default tab size (32px row) in all three bars,
  each bar full width with one bottom hairline. The sidebar's filter row has
  the same height and hairline, so the header reads as one band.
- **Close on demand**: the tab in front always shows its ×; the others show it
  on hover, in a slot that keeps its width so labels never shift. "+" is the
  same xsmall ghost button in every row.
- **Counts and environment words** sit inside the tab's text, right after the
  label (small, muted or environment colour), never as separate chips.
- **Toolbar**: shortcut hints inside buttons are plain faint text, not key
  caps (as in the Claude desktop app's menus); Cancel uses a stop glyph that
  can't be read as a checkbox. The production line replaces the title bar's
  hairline instead of adding a second one.
- The "+" menu names production and staging connections before they are opened.
- **Panes, after the Claude desktop app**: the output (Results / Messages /
  Activity / Plan) is a bottom panel whose tab row ends with the receipt and
  two controls, maximize/restore and hide/show; a hidden panel keeps its tab
  row docked at the bottom, and a run or a click on a tab brings it back.
- **Location row** under the query tabs reads like a file path,
  `connection / database`, earlier parts muted.
- Query tabs carry a file mark (a spinner while running). The sidebar filter
  reads "Filter, or ? to search": "?" opens the palette. A table with a query
  tab open carries a small accent dot in the sidebar.


## v2 phase 1 (built from the approved canvas "Jnana v2 phase 1")

- Inspector pane at the right edge (⌘I, toolbar toggle): Columns · Indexes · Constraints · DDL; follows the tree selection while open; resizable, 340px default.
- Location row: `connection / database / schema ⌄`; the schema menu shows the exact switch statement. Right side: Format SQL (⇧⌘F), word wrap, find.
- Output panel "⋯": Dock bottom / right / fill (⇧⌘\ dock, ⇧⌘M maximize, ⇧⌘J show/hide). ⌘J stays Toggle activity.
- Title bar: sidebar toggle, Back / Forward through visited query tabs (Alt+←/→; ⌃- / ⌃⇧- on macOS, since ⌘[ ] indent in the editor).
- Query tab menu (chevron): Rename… (F2), Duplicate, Move to connection, Copy SQL, Close other tabs, Close tab.
- A run finishing out of sight puts a primary dot on its query tab (and connection tab) until seen.
- Status row over results for multi-statement runs or warnings; opens to one line per statement.
- Empty states are command lists with shortcuts; no connection lists saved connections.
- Sidebar: Favorites, Recent, schemas; row "⋯" menu; Group and sort (by schema/type, by name/size).
- Pane layout is remembered in `layout.json` beside the preferences.

## Results: raw view and copy (approved canvas "Jnana results: raw view and copy")

- Raw (Ctrl+Shift+R) swaps the grid for selectable mono text in one of six formats: text table (psql style), CSV, tab-separated, JSON, Markdown table, SQL INSERT. The same text is what Copy puts on the clipboard.
- Copy (Ctrl+Shift+C): all fetched rows or the selected rows, in the remembered format, with column names and NULL options; the button confirms "Copied N rows as <format>".
- Rows are picked with Shift+click (range) and Ctrl/⌘+click (toggle); Esc clears. The right-click menu has Copy cell, Copy N rows, Copy column, Copy N rows as ›.
- Grid matches the mockups: 30px header without column dividers, 12px mono data, no row hairlines (`table.row.border` is transparent).
- Copy and Raw cover the fetched rows (up to the row limit); Export shares the same format code.
