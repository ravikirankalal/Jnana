# Phase 29: Activity beside the results

One thing: a table or query tab's Activity. The Agent panel's Activity is not
part of this phase and does not change.

## Before

Each table and query tab had its own Activity docked under the grid, opened by
the bottom line's toggle or ⌘J, closed by Esc: one row per query, newest
first. The log kept the outcome as words, never the rows, and a run of several
statements showed only the last result with rows.

## Now (board `result-activity`)

- The output has a tab row: **Activity**, pinned at the left, then one tab per
  result set of the last run, then Plan; the time, find, Raw, Copy and Export
  are on the line under the result.
- The row (board `result-tabs`, "go with option A, name tabs"): each result
  is led by its statement number and named; rows as `500+` when the server
  has more; marks for unsaved edits, kept rows and an agent's run; Activity
  counts what is new and shows running or failed; hidden tabs are counted at
  each end; ← → cross between Activity and results. A table tab's result is
  "Rows", and its commands stay in the path row.
- Activity reads as the Terminal tab does: one block per statement, oldest
  first, newest at the bottom; who ran it, name, reason, time, duration,
  outcome icon; the statement; the result, the client's words or the error.
  No prompt, no input.
- A table tab has Activity and its one result.
- The docked panel and the bottom line's toggle are gone.

## Decisions (approved: "go with your suggestions", the board as shown)

- The user's: Activity is a tab beside the results, looks like the Terminal,
  takes no input; one tab per result; the Agent panel is untouched.
- The user's: a result in Activity shows **5 rows**, then "Show all N rows",
  which opens them in place. The Terminal keeps 10 (`row_limit`).
- The user's: reuse the Terminal's elements. Its block parts are library
  components (`crates/ui/src/system/rows/log_parts.rs`) that the Terminal and
  `LogBlock` both draw with.

1. After your run of one statement, its rows come forward; Activity when it
   failed, was refused, was not sent or returned none. A run of several brings
   Activity forward as it begins, since only it shows them all; a tab you pick
   meanwhile stays. An agent's run never moves you off the tab you are on.
2. Each block's result is kept in memory (first 500 rows, the last 50 results
   per tab), gone when the tab closes; older blocks keep their words.
3. No grouping: one block per run.
4. "Run it" is removed. "Open" is "Go to statement". A block copies the
   statement, the result or both (and literal SQL for bound values). No bar on
   a chosen block (the user, 23 Dec): these are in its right-click menu, which
   ↵ or Shift+F10 opens for the block chosen with ⌘↑ / ⌘↓.
5. Jnana's own reads are one folded block, "N statements, hidden", with "Show
   them"; with the "show Jnana's reads" preference on they are unfolded. A
   failed one is never folded.
6. No filter bar; ⌘F finds in the log's statements.
7. A result tab is named by its query's name, else "Statement N"; a statement
   without rows gets no result tab.
8. An agent's block has its mark and name and the second line
   "LedgerBot, step 7".
9. After a failed run the earlier rows stay in their tab, named with their
   time.
10. Esc closes nothing here: it cancels the run at once.
11. Activity is not kept across restarts.

## Entry points

The Activity tab, ⌘J and the palette's "Show activity", the lost-session
strip's "Show in Activity", a failed or unsent run (it comes forward), and the
failed result's words ("on its row in Activity"). On the row: a result tab,
← → and Enter, the counts at either end, and the tooltip; ⌘F in the grid
opens find on the line under the results.

## Folding a result back (board `result-collapse`)

An opened result says "Show less" under its rows and in its result bar, in
Activity (back to 5 rows) and the Terminal tab (back to 10); a printed result
opened with "Show more" says it under its lines (back to 200). The block's
menu has "Show all rows" or "Show less" after the copies. Folded from the foot
or the menu with the block's head above the view, the head comes to the top;
folded from the bar, nothing scrolls. The focus lands on the "Show all" line.
A sort and a selection do not survive; rows are never dropped and nothing
runs. To see on screen: that neither fold jumps or flashes.

## QA (not yet done)

On screen, on each engine: the tab row beside maximize and hide; block spacing
and scroll to the newest; the grid's height in a block, before and after "Show
all"; the agent's block; ⌘F; a long log's speed and scrolling.

## A long log

Blocks more than a viewport out of view are spacers of the height they had. A
grid is made only for a drawn block: at once if it is on screen, else two a
frame with its box held. Grids and statement colours are kept across tab
switches. A first look builds the newest 16 blocks and measures the older
ones eight a frame. `JNANA_TIMING=1` logs the switch and every draw.

A draw builds the block list once, and works only for blocks near the view:
each statement's words (its text, the bound values written out, the grid's
spoken name, a Raw result's lines) are made once and kept with the entry, a
height is guessed only for a block never built, and the tab row keeps its
count of the blocks until what it counts changes. New statements of the
user's and the agent's are coloured as they are logged, the newest sixteen of
a batch, so the switch to Activity finds them made. `JNANA_TIMING=1` also logs
the whole frame, from the tab's render to after its paint.

A drawn block's grid with none of its box on screen is not drawn
(`WhenSeen` in `ui/src/system/rows/long_log.rs`, used for a block's grid by
`query/src/grid_view.rs`, so the Terminal too): the box keeps its height and
name, and the grid is judged at its place after the scroll, so none is ever
blank. It is drawn even off screen while it has the focus, a selection, picked
rows, an open cell editor or an open header menu. While the accessibility tree
is read, every built block's grid is drawn. A grid made off screen asks for no
extra frame.

A block's grid with nothing at it is not a table: `query/src/grid/still.rs`
paints header and cells from the table's state as one element, with no element,
id or listener per cell, at the same places. It becomes the `DataTable` at once
when the pointer moves over it, on focus, selection, an open menu or an
accessibility reader; after a scroll only once it has rested 150 ms under the
pointer (`query/src/grid_view/pointing.rs`); and goes still when the pointer
leaves. A press or a sideways wheel on a still grid makes it live, draws it and
is then dispatched again, so the first press counts. A grid with find hits,
marks, edits, picked rows, or a scrollbar that always shows is never still. A
query or table tab's large grid stays a `DataTable`; its headers are plain
(name, type, sort, pin, active marks; no ⌄, no tooltips) until something is at
it, at the same size. `LogBlock` and the Terminal's blocks build only menu
closures for what shows on use, and are unchanged. To see on screen: that the
swap between still and live moves no pixel of text.

A wheel step draws more than the log: gpui marks a scrolled view's parents
dirty, so the query tab around it (the editor, its gutter, the toolbar and the
result tabs) is drawn again. `time_scrolling_a_long_activity` (ignored, in
`tab/ui_tests.rs`) measures that share; `scrolling_a_long_activity_repeats_no_work`
pins that a scroll repeats no work.

gpui draws the whole window for a notify or hover anywhere in it, so Activity
is its own view, embedded cached (`query/src/tab/log_view.rs`): a frame
provoked elsewhere reuses what it drew, the tab's own editor included: on a
notify of the tab the view compares everything the drawing reads (`LogFacts`,
`tab/log.rs`) with what it last drew from. It draws again when those differ,
something inside it does, its size changes or gpui redraws the whole window
(focus, a press on something clickable, a tooltip). While the accessibility
tree is being read it is drawn each frame, as gpui leaves a reused view out of
the tree. The Terminal's transcript is not cached: its last item is the live
prompt, drawn from what you type, and it scrolls with the blocks above it; and
a cached gpui view takes its size from the style it is given, not from its
content, so the blocks alone cannot be one at their own height.

The results grid is cached the same way (`query/src/grid_view.rs`), wherever it
is drawn: a query or table tab, a Terminal block, an Activity block. Its rows,
edits, marks and columns live in its `TableState`, so **every change to the
delegate must `cx.notify()` the table**; the preferences and the theme are
observed. It draws one extra frame after its width changes, as the kit's header
picks its columns from the width of the frame before.

The spacer rule and the follow rule are the Terminal's own, shared
(`ui/src/system/rows/long_log.rs`). Activity follows new blocks only when
already at its foot; a run the user starts brings it there, as their ↵ does in
a Terminal.
