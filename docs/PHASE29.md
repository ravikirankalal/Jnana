# Phase 29: Activity beside the results

One thing: a table or query tab's Activity. The Agent panel's Activity is not
part of this phase and does not change.

## Today

- Each table and query tab has its own Activity, docked under the grid
  (`crates/query/src/tab/docked.rs`), opened by the bottom line's toggle or ⌘J;
  Esc closes it, and a failed run opens it.
- It holds what the tab's runs sent (yours, an agent's, Jnana's own), read from
  the in-memory statement log. One row per query with a strip of its runs,
  newest first, with a filter and "Show Jnana's reads". A selected row offers
  Open and Run it. What was never sent is in rows of the tab's own.
- The log keeps the outcome as words ("SELECT 128"), never the rows.
- A run of several statements keeps one output each, but there is no control to
  switch between them: the grid shows the last one with rows.

## Target (board `result-activity`)

- The output has a tab row: **Activity**, pinned at the left, then one tab per
  result set of the last run, then the receipt and commands as today.
- Activity reads as the Terminal tab does: one block per statement, oldest
  first, newest at the bottom; who ran it, name, reason, time, duration,
  outcome icon; the statement; the result, the client's words or the error.
  No prompt.
- A table tab has Activity and its one result.
- The docked panel and the bottom line's toggle go.

## Decisions taken

- The user's: Activity is a tab beside the results, looks like the Terminal,
  takes no input; one tab per result; the Agent panel is untouched.
- The user's: a result in Activity shows **5 rows**, then the Terminal's "Show
  all N rows" line, which opens them in place. The Terminal tab keeps 10. It
  is a property of `LogBlock` (`row_limit`), not a second component; Grid and
  Raw alike.
- Proposed on the board: Activity pinned left; its tab shows running and
  failed; `LogBlock` and `ResultTabs` are library components
  (`crates/ui/src/system`). `LogBlock` is drawn as the Terminal's block is; the
  Terminal still draws its own until T2.

## Open questions

Each has the recommendation the board follows.

1. **Which tab comes forward after a run?** The last result with rows; Activity
   when the run failed, was refused or returned none. An agent's run never
   moves you off the tab you are on.
2. **Rows in Activity.** The log has none. Keep each block's result in memory
   (first 500 rows, the last 50 results per tab), gone when the tab closes;
   older blocks keep their words ("SELECT 128").
3. **Grouping.** None: one block per run, as the Terminal. The run strips and
   "4 runs" go.
4. **Run it.** Remove: Activity runs nothing. "Open" becomes "Go to statement".
5. **Jnana's own reads.** One folded block with "Show them"; the switch goes.
6. **Filter.** No filter bar; ⌘F finds in the log's statements.
7. **Result tab names.** The query's name, else "Statement 2". A statement
   without rows gets no result tab.
8. **The agent's name.** Its mark with the name on hover, as the Terminal, plus
   the second line "LedgerBot, step 7" so who ran it is read without hovering.
9. **After a failed run**, the earlier rows stay in their tab, named with their
   time.
10. **Esc** no longer closes anything here: it cancels the run at once.
11. **Keep Activity across restarts** like the Terminal? No, as today.

## Tickets (after approval)

- T1 `LogBlock` and `ResultTabs`: finish what the answers change.
- T2 Terminal draws its blocks with `LogBlock` (no visible change).
- T3 A tab's log store: blocks from the statement log and the tab's unsent and
  transaction rows, with retained results (Q2).
- T4 Query and table tabs: the tab row, result tabs, the Activity view;
  ⌘J, Esc, run and failure selection; the transaction line.
- T5 Remove the docked panel, the bottom line's toggle and the parts only they
  used (`DockedPanel`, `ActivityRunRow`, the old view); keep `activity::groups`
  where the palette and agents use it.
- T6 Automation and agent answers that name the panel; `docs/HLD.html`; QA.
