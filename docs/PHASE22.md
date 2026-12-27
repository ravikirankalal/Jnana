# Phase 22: the table tab is for viewing data

Phase 22 builds what the user approved on the canvas "Jnana phase 22: table tab" (slug `c5d8f054-1fde-4074-8731-516a76e61ace`, https://claude.ai/artifact/RS12a8JGZUW4pxk2U6NTuf) on 16 Dec 2026: board TT (version 1797434057-81fb), then the Aggregation change to TT5/TT5b and board DS22 (version 1797435429-e5fa). The local mirror is `docs/prototype/phase22-table-tab/` (`TT.dc.html`, `DS22.dc.html`, `Main.dc.html`, `DSMain.dc.html`). The canvas is the blueprint: draw any change there first.

Status: **built on branch `phase22/table-tab`, QA screenshots taken** (see "Status" at the end). Branch `fix/run8-leftovers` also carries the Run 8–10 fixes (see "Also on this branch").

Since changed (board `table-query-bar`): the query bar is now a block above the Activity | Rows tabs, with the table query always shown read-only over the filters. The Pills / SQL switch is gone, and running never changes which of those tabs is in front. Where this page says "query bar" or "Pills | SQL", read it so.

## Why
A table tab exists to look at a table's data. Its SQL editor duplicated the query bar, which already shows the query as pills and as SQL. Viewing and editing schema is out of scope here (Table details ⌘I stays; a schema tab comes later); the most a table tab says about schema is each column's type.

## Decisions (user, canvas approved)
| # | Decision | Frames |
|---|---|---|
| 1 | **No editor in table tabs.** The SQL editor, its splitter, Format SQL, Word wrap, Find in SQL, Explain, Run file, ⌘1–9, Statements ⌘E, Ln/Col, panel Hide/Maximize/Dock and auto-loading `<table>.sql` go. Duplicate in the tab menu is replaced by **Open as query** (opens a query tab with the table query, not run; no shortcut). | TT2, TT3, TT10 |
| 2 | **No output tab bar.** The Results | Activity row is removed. The run time, Edit, Raw, Copy ▾ and Export move to the right end of the path row, then a divider, then Open as query. **Replaced by phase 36** (docs/PHASE36.md): the commands stand on the result's tabs. | TT3 |
| 3 | **Messages goes from table tabs** (query tabs keep it). Row count stays in the paging line; errors, "Couldn't connect", a lost session, a refused run and a cancel show in place of the grid with Retry and Copy error; server notices go to this tab's Activity. | TT12, TT13 |
| 4 | **Activity** is an icon toggle with a count badge at the right end of the paging line; it docks this tab's Activity over the lower grid (resizable, Esc when focused, ×). ⌘J stays the global Activity. | TT11 |
| 5 | **Path row** shows the table's own location: "Shop / shop / lab / cart_lines" (built already in d31e8be). | TT3 |
| 6 | **Bar buttons are icon-only.** Label slides out on hover or focus (150 ms ease-out, 120 ms hover delay, reduced motion shows it without sliding); name and shortcut only in the tooltip. Applies to Views, Add filter, Clear all, Run, Retry, Copy error, Edit, Raw, Copy, Export, Open as query. Text stays only where it is a value: chips, Limit 100, Pills | SQL, timing, row counts, paging links. | TT14 |
| 7 | **One height per bar**: every control 24 px, centred on one line; icon buttons 24 px squares 4 px apart. **Run** is the filled primary 24 px square (▶); its "not yet run" dot sits on the corner. Icons 14 px (12 px in chips), stroke 1.25 px, ink cropped so every glyph reads the same size. No review marks inside app frames. | TT14 |
| 8 | **Column headers**: marks on the left, name and type right-aligned, every data type. Marks in a **2×2 grid**: pin and sort on the name line, filter and ⌄ (column menu) on the type line, fixed cells, 16×16 targets. At rest only active marks show, in the accent, and the column name turns accent too; on hover the inactive ones appear muted. Clicks: pin toggles, sort cycles asc → desc → off, filter opens that column's filter. Types always shown in table tabs, whatever the "Show column types" preference. | TT3, TT3b |
| 9 | **Cells right-aligned** in every column and type, one mono font; a long value is cut to fit and ends in one "…" on the same right edge. | TT3 |
| 10 | **Shaping the data**: filter, sort, pin, hide and width exist; new are Group by (count per value; double-click a group filters to it; Edit off while grouped), moving columns (drag a header, or Move left / Move right) and an "n hidden" chip. | TT5, TT6, TT9 |
| 11 | **Recent views**: a view = filters (All of / Any of), sort, group, pinned, hidden and ordered columns (not width, limit, Pills/SQL, paging or scroll). The last 10 unique views per connection + schema.table, newest first, kept in `table-views.json` beside `column-pins.json`. A repeat moves to the top. A view is saved when a new filter, sort or group finishes loading; pin, hide and move update the top entry. Switching re-runs only if filters, sort or group differ, and asks first if there are unsaved edits. **Views** button (history icon) at the start of the query bar; the list shows one line per view, and the current and hovered rows expand to their SQL (mono, highlighted, up to three lines, fade). ⌥⌘[ ⌥⌘] step back and forward (Alt+[ Alt+] off macOS). | TT7, TT8 |
| 12 | **Aggregation** in the column menu: Count, Sum, Average. Each has a Σ compute button; the value appears in place (mono, right-aligned) with ↻ refresh; a spinner while computing (click to cancel); a short red error with the full one in the tooltip and Activity. One query per button over **all rows matching the filters**, shown in this tab's Activity as the user's. Values kept per connection, table and view; a changed filter is a new view, so blank until computed. Sum and Average only for numbers ("Only for numbers"); Count counts non-null values. Footer: "All rows matching the filters · as of 14:21" or "All rows · …". The menu stays open while it runs. | TT5, TT5b |
| 13 | **⌘↵** in a table tab re-runs the table query, like ⌘0. **⌘F** finds in results from anywhere in the tab. Double-clicking a column in Table details does nothing in a table tab. | TT15 |

## DS22: new shared parts (crates/ui, approved)
Built first, then used by the table tab. Each part's anatomy, states, keys and kit base are on board DS22.
1. **Hover-label icon button** (`RevealLabel` child with `with_animation`; primary and ghost; disabled; tooltip with shortcut; corner dot).
2. **Header marks grid** (2×2 slots, rest / hover / active).
3. **Corner toggle with `CountBadge`** (accent fill, dark figures for contrast; 1, 9, 99+, none).
4. **Views menu row** (one line / expanded SQL, current ✓, selected, Previous/Next footer).
5. **Docked panel** (header, resize handle, close, Esc).
6. **`ValueRow`** menu row with a value slot and compute / refresh / spinner / error.

The six small decisions DS22 proposed are approved: the Activity panel is a split (the grid ends above it); a 120 ms hover delay before a label slides out; Run's label padding 8 px each side; Esc closes Activity only when focus is in it (in the grid Esc still cancels a run); keyboard path into header marks is ↑ from the first row then Tab; the column menu and Views list become Popover + List so rows can stay open while computing.

Kit gaps (plans on DS22): Button can't animate label width; Badge figures are white (2.7:1 on the accent); PopupMenu doesn't expose row hover/selection and closes on any click; the kit table's own sort arrow must be off and its headers take no focus; the kit resizable splits rather than overlays; GPUI has no mask for the SQL fade (use a gradient overlay).

## Work by owner (proposed)
| Owner | Work |
|---|---|
| shell-owner (`crates/ui`, `crates/app`) | DS22 parts 1–6 in crates/ui with tests; path row actions and Open as query; ⌘↵ / ⌘F routing in table tabs; Activity toggle and docked panel. |
| query-owner (`crates/query`) | Table tab without the editor (remove editor, splitter, output bar, Messages in table tabs); error / cancel / lost-session states in place of the grid; header marks grid, right-aligned headers and cells, types always shown; Group by, move columns, hidden chip; recent views (`table-views.json`) and the Views list; Aggregation queries and their stored values. |
| explorer-owner | Palette entry for Open as query; check Table details double-click in table tabs. |
| docs | HLD, DESIGN and AGENTS updates when built. |
| QA | A run against TT and DS22 at 2× in dark and light, then live DBs. |

Each owner confirms the plan against the code before starting; split into tickets in `docs/TICKETS.md`.

## Also on this branch (Run 8–10 fixes, not yet in main)
Agents wait while the user decides (dialogs, palette, dropdown menus, the connection menu; not right-click menus), each held call ends at its own wait with `needs_user` / `user_deciding`, names what is open everywhere, and lists the statement in `not_run`; held time shows in the block and the answer (`held_ms`, `held_for`); a session that says goodbye frees its name and connections at once; the terminal draws only blocks near the view and saves transcripts in the background (the 7,000-row freeze); Postgres user-defined types are named; an agent's Autocommit mode is pinned; table tabs show the table's own schema. QA Runs 8–10 are in `docs/qa/MASTER-QUERIES.md`.

Known gaps: right-click context menus don't hold agents (the kit has no open/close callback); a held call with no connection open at all shows only in the status bar and terminal strips; the terminal clock repaints the whole tab once a second.

## Status
**Built** (decisions 1–13 and DS22 parts 1–6): the table tab has no editor, output bar or Messages; the path row ends with run time, Edit, Raw, Copy, Export and Open as query; a failed, refused, cancelled or lost load shows in place of the grid with Retry and Copy error; server notices go to Activity; the paging line's Activity toggle docks this tab's own Activity (rows carry `RunRequest.tab` / `ActivityEntry.tab`, `apply_edits_for` included); Group by and the column menu's Count, Sum and Average; moving columns and the "n hidden" chip; recent views (10 per table, `table-views.json`) with ⌥⌘[ ⌥⌘]; ⌘↵ and ⌘F in table tabs. QA screenshots (2x, Postgres and MariaDB, dark and light) are in the branch.

**Known gaps**
- The Views list is not the kit List component (a hand-built list of `ViewRow`s in a Popover).
- A column header does not stay highlighted while its menu is open.
- The docked panel has no shadow (the kit has no upward shadow token); it has a hairline top edge.
- Phase 21 gaps found in QA, for the user to decide by mockup: no unseen-run mark on the scratch tab, and no scanning mark on the connection switcher's "+".

**Tested**: the workspace test suite passes; the live suite passes 42 of 42 on Postgres, MariaDB and Oracle FREEPDB1; QA covered Postgres and MariaDB in dark and light and smoke-tested Oracle in both (screenshots in `docs/screenshots/qa-phase22/`).

**Not tested live**: the refused and held states and the ⌘↵/⌘F guard behind an agent's prompt (they need an approval to produce; headless tests cover them). Skipped live checks that need grants or seeds the local test user lacks: the MariaDB and Oracle `lab` fetch timing, `live_console_mysql_without_process`, Oracle kill and cancel.
