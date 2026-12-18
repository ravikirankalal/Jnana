# Phase 23: the query tab

The query tab becomes consistent with the table tab, and an agent's work in a
query file becomes as visible as its work in a terminal.

The first phase drawn with Rust boards (`crates/mocks`) instead of canvases.

## Scope

1. **Query files, both hands.** Create, edit, delete, and move between folders
   — the user and an agent can each do all of it.
2. **Running, both hands.** One statement or the whole file, user or agent.
3. **The query tab's activity.** The Messages destination goes away; activity
   docks in the lower pane with its toggle at the bottom right, exactly as the
   table tab does it, and shows **this tab's** runs only.
4. **The terminal's conventions.** The same wording and the same truths the
   terminal gained in #137.

Out of scope, by the user's instruction: **the sidebar Agent panel stays per
connection and is not touched.**

## What already exists

Agent tools: `open_file` (creates when missing), `read_file`, `edit_file`,
`save_file`, `run_file` (one statement or the whole file), `delete_file`,
`release_file`, `open_table`.

Scripts panel: New script, New folder, Rename (F2), Move to Trash (⌘⌫)
(`crates/scripts/src/view.rs`).

The table tab's pattern, which the query tab adopts: a paging line whose right
end carries the Activity toggle, the panel docked between the grid and that
line via `jnana_ui::docked_split`, and what the server said shown under each
run's row (`crates/query/src/tab/table_tab.rs`, Q22-7).

## Gaps and defects

Found by reading and by QA Run 23 (headless; the screen was locked, so the
Agent panel and the strip were read from code, not from a rendered frame —
**confirm both on screen before closing the phase**).

| # | What | Where |
|---|---|---|
| 1 | No `move_file` / `rename_file` tool: the agent cannot do what the user can | `crates/app/src/agents/file_tools.rs` |
| 2 | No "Move to…" for the user either, only Rename within a folder | `crates/scripts/src/view.rs` |
| 3 | `release_file` writes **no row anywhere** and carries no step number: an agent lets go of the user's file and nothing says so, where a terminal logs "{name} left" | `file_tools.rs`, `agent_steps.rs` |
| 4 | One whole-file run recorded its three statements as `named_by` user, "Qa32Bot client" and Qa32Bot — three authors for one run, and the raw MCP client name leaking into a stored field, though the agent was told `named_by: "agent"` for all three | `history.db`, the run path |
| 5 | The query tab keeps no history: the strip above the editor is overwritten by each step and cleared on release | `crates/query/src/tab/agent_ui.rs` |

Defect 4 is the same class as the client-name leak fixed for terminals in
#137.

## Components added to the library

Extracted from code that exists today, not invented, so the two tabs share one
piece rather than resembling each other:

- **BottomLine** — the paging line, with an end slot for the Activity toggle.
  (May turn out to be `results_ui` grown an end slot; shell-owner to decide.)
- **ActivityRunRow** — a run, with the server's own words folded underneath.
  The load-bearing one: it is what lets Messages disappear without anything
  being lost.
- **AgentStrip** — the strip above the editor.
- **FolderPicker** — the destination picker "Move to…" opens.

Refused: `GridPreview` and `SqlPreview`. They would be static stand-ins for the
live grid entity and the kit's live editor — components **the real screen would
never use**, so a board built on them proves nothing and is free to drift. The
rule this sets: *a component enters the library only if the real screen will use
it*; a board shows a plainly-marked placeholder instead.

### Adoption is a condition of the phase, not a tidy-up

A component may land before the screen adopts it, but the phase is not done
until the real screen uses it. A component only the boards use is the very
thing the rule forbids — it is free to drift from the app from the day it is
written. So these are owed, and **any of the four still unadopted when the
phase closes is deleted, not kept**:

- `render_below` is rewritten to build `BottomLine`, and the query tab calls
  `results_ui.render_below(Some(toggle))` (query-owner). `ResultsControls` is
  already shared by both tabs and `render_below` already takes an end slot —
  the query tab simply never calls it and draws its own footer instead
  (`tab.rs` around 3314–3335). Without this rewrite `BottomLine` is a
  board-only prop and must go.
- Activity's `render_row` wraps its `QueryRow` in `ActivityRunRow`
  (query-owner).
- The query tab's strip uses `AgentStrip`, dropping its local `released_text`
  (query-owner).
- Scripts' "Move to…" wires `open_folder_picker` (shell-owner).

### Deferred

The terminal's agent strip is a separate one-line strip on the tab chrome with
its own copy, and was **not** merged into `AgentStrip`. "The same conventions as
the terminal" may want that later; it is a terminal-owner change to drawn code
and would widen this phase.

Follow-ups found while building the phase, each left out on purpose:

- **The terminal cannot say a transaction's outcome is unknown** (the user's
  decision, 18 Dec 2026: its own phase, with a board first). When a session is
  lost or closed with a COMMIT in flight, the terminal has no transaction-level
  "outcome unknown". A typed `commit;` gets the generic "may or may not have
  run" line, not the approved `COMMIT_UNKNOWN` sentence, and terminal-owner's
  reading (unconfirmed) is that the transaction's earlier writes keep
  "○ Uncommitted". Its proposal: the margin word "Outcome unknown" on each
  write, a transaction line "Writes, outcome unknown: the connection dropped
  while COMMIT ran. Check the data before you redo any of it.", and the
  `COMMIT_UNKNOWN` sentence on the COMMIT block. It also needs
  `TxnOutcomeUnknown` forwarded as a registry event.
- **⌘J's global Activity does not mark a rolled-back transaction's writes.**
  Only the tab's docked panel does, because `activity` cannot see `query`,
  where `Transactions` lives. Move `Transactions` where both can see it.
- **A typed connect error.** `ConnStatus::Failed` is a plain string, so the
  server's words and the operating system's cannot be told apart, and a connect
  failure reads "The driver said: …". A typed error from `jnana-db` through
  `jnana-connections` would let the server's own words be quoted as such.
- **Which limit stopped a code run.** A time, step or memory limit stop reads
  "Stopped by Jnana". The reason belongs in a separate field beside
  `cancelled_by`, so `CancelledBy` keeps meaning only who.
- **When a stop was asked for.** Board `q23-agent-in-file` shows the tooltip
  "You pressed Esc at 15:19; the server cancelled the statement." Who stopped a
  statement is recorded; when they asked is not, and it was not derived from
  the statement's start time. The tooltip shows the server's own cancel text
  until a request time is recorded beside `cancelled_by`.
- **The Always-allow explanation is shown nowhere.** QA run 24 found it
  attached as a tooltip to the write card's plain Allow button, so a screen
  reader described a one-time Allow as a standing permission. The tooltip was
  removed. The ▾ beside it cannot take a tooltip, and a description line under
  the "Always allow writes" menu item is new UI that needs a board. The copy is
  kept in `crates/terminal/src/tab/allow.rs` (`always_copy`).
- **Code runs stored before this phase read plain "Stopped".** They recorded
  `"agent"` both when the agent stopped its own run and when its client left,
  and the stored record cannot tell which. They are read as a legacy value and
  shown as "Stopped", naming nobody. New runs store `"agent_stopped"` or
  `"agent_left"` and read "Stopped by {agent}" or "Stopped: {agent} left".
- **A downgrade rewrites those new runs as stopped by Jnana.** A build older
  than this phase cannot parse `"agent_stopped"` or `"agent_left"` in
  `runs.jsonl`. It skips the line, sees the run as unfinished, and at startup
  appends a "stopped by Jnana" line, which is newer and wins in every build
  afterwards. Only runs stopped from the agent's side are affected. Say so in the
  release notes. From this phase on, a stored `by` value a build does not know
  reads as `Unknown` ("Stopped"). `RunOutcome`'s `status` has the same
  skip-then-rewrite weakness and no catch-all yet.
- **A code run that quit cut short is stored as "Completed".** When an agent's
  code returns while a file statement it started is still running, the head
  reads "Code finished · statements still running in {file}" until they end.
  That is a live override; the stored outcome is `Completed` from the moment
  the code returns. If Jnana quits while those statements run, the record reads
  "Completed" on the next launch. The fix is a stored
  `Completed { still_running }`, updated when the statements end or Jnana quits.
- **Earlier result sets of a whole-file run cannot be reached.** The user had
  the "Ran n statements" receipt and the "Statement x of n" drop-down removed
  (18 Dec 2026) and will design their replacement later. After a whole-file
  run the grid shows the last statement that returned rows, else the last
  statement. Nothing switches it to an earlier statement's rows; selecting a
  run's row in the docked Activity does not change the grid. Re-running the
  one statement executes it again. The count of statements run, and "2 of 5"
  for a stopped script, are shown nowhere.
- **Esc with a grid cell selected takes three presses.** The data table is the
  kit's component and uses the first Esc to clear a cell selection; the second
  closes the docked panel and the third cancels a running statement. The user
  decided (18 Dec 2026) to leave the grid's Esc as it is, so the rule "Esc
  closes the panel from anywhere in the tab" holds except while a cell is
  selected. This is not a defect.
- **A cancel cannot be observed in a headless test.** `QueryTab::cancel_by`
  sends the cancel through `jnana_ui::on_tokio`, outside gpui's deterministic
  scheduler, so a test that presses Esc and then reads `probe.cancels()` races
  a real thread. `esc_closes_the_docked_panel_only_from_inside_it` therefore
  covers the panel only. Two existing assertions are weaker than they read:
  `crates/app/tests/sessions.rs:137` and `:139` expect zero cancels with
  `cancel_off`, and would also pass if the cancel had merely not run yet.
- **Keystroke tests that do not check focus.** Eight `simulate_keystrokes`
  calls in `crates/query/src/tab/ui_tests.rs` (lines 126, 131, 182, 191, 263,
  875, 878, 886) press a key without first asserting where focus is. A key
  that lands nowhere reads as product behaviour.
- **Narrow panels.** Below about 520 px every columned `QueryRow` gives its
  name and SQL no width. Older than this phase; the docked panel does not reach
  that width today.
- **Result history and result comparison are removed** (the user's decision,
  18 Dec 2026). The Result history tab, its comparison of two runs, every
  entry point to it (the palette's "Show result history" and "Show all runs",
  the editor menu item, the History button on a result's status row,
  Activity's "Show runs", the terminal block's menu item) and the automation
  tool `history_read` are gone, with the `crates/history` crate. Jnana **no
  longer saves result sets**, and the palette's query preview no longer says
  how many results were kept. The kept-result preferences ("Keep a result up
  to", "All kept results", "Keep results per connection") are gone. History,
  the store, stays: run records, statement names, the palette's Queries (⌘Y),
  recent and often-used suggestions, the terminal's shared history,
  `recent_runs`, `history_search` and Clear history. A saved session that had
  a Result history tab open still restores; that tab is skipped.
- **Result sets already saved stay on disk.** The user chose to leave the
  ones in `history.db` untouched, not to delete them at launch or migrate the
  schema. Nothing can display them any more, and they are unencrypted real
  data (mode 0600, Production included) that nothing prunes except the run
  limit; **Clear history** in Preferences is the way to remove them. A later
  phase may drop the result tables and compact the file, once the user says
  they are not wanted.
- **For the release notes of the next alpha.** Say that users who had kept
  results lose the ability to view them, and that the data stays on disk until
  they clear history. Also say that the Result history tab, Compare and
  `history_read` are gone, and that the Keep results switch and the kept-result
  limits in Preferences are gone with them.

## Boards

In `crates/mocks/src/q23.rs`. Boards 1–4 cover the lower pane only, which is
the part that changes; the grid area is an openly meta placeholder, never a
convincing fake.

| id | shows |
|---|---|
| `q23-results-closed` | the new default: bar, grid area, bottom line, Activity toggle at its right. No Messages |
| `q23-activity-open` | the docked panel, this tab's runs, the server's words under each run row |
| `q23-run-failed` | where an error lives now that Messages is gone |
| `q23-agent-in-file` | an agent's steps in this tab's panel, and the release row that defect 3 is missing |
| `q23-move-to` | the new "Move to…" and its folder picker |

## Decisions for the user, carried on the boards

Stated in each board's note so they are approved or overturned from the render,
not settled quietly:

1. **A failed run keeps the last good rows**; the grid does not clear. Clearing
   throws away what the user was reading because of an error that already has
   its own place, and neither the terminal nor the table tab erases earlier
   output on a failure. Rejected alternative: clear.
2. **Kept rows are labelled stale** — "Rows from 15:18 · this run failed" on the
   bar, and the same words on the panel's failure line so the two surfaces
   agree. Keeping context is only safe if nothing lets old data pass for new.

## Not drawn

The gutter ✗ beside a failing statement: boards 1–4 have no editor area.

## For QA (run 24)

Each of these is something no test written in this phase can reach. They are not a general regression list; they are the specific holes.

1. **One author per run, in a real `history.db`.** Drive one whole-file `run_file`, then read the file: every statement of the run has one `named_by`; it matches what the agent was told (its registered name for names it sent, Jnana's for names Jnana filled in); and neither `user` nor a client program name (`"… client"`) appears anywhere. Then `open_file` with text followed by `run_file` with no names — the path that originally produced `user`. The unit tests observe the event, not the file, so only this proves it.
2. **An agent's `run_file` statement stops when its code run ends.** Stop a code run while one of its file-run statements is still going; the statement must stop, and the row must name whoever ended the run. Also the timing case: end the run *between* two statements of the file, and the rest must be listed "Not run" rather than starting. `set_between_statements_for_test(agent, cx)` puts a tab in that state directly.
3. **A file run that stops partway, told the same both ways.** The agent's `not_run` list (`run_segments`) and the panel's "Not run" rows (`complete_run`, plus `list_unsent` for parts never sent) come from separate code paths. Headless tests pin a refusal and a failure, inside the last part and before later parts. Three cases they cannot reach, to check on a real connection by comparing the agent's answer with the panel:
   - **A held COMMIT** under Confirm commits with a transaction open: the simulator cannot set this up, so nothing compares the two accounts.
   - **A real `wait_ms` ending.** The test stages the timed-out state by hand, because a simulated run finishes instantly. Run a slow statement mid-file with a short wait: the panel must say the statement is still running and list the later statements as "Not run", and the agent's answer must show the same statement with `status: "running"`.
   - **The fallback summary row.** If no running statement was recorded when the wait ended, the panel's summary row names the last statement of the part that was running. Check it names the same statement as the agent's `statements`.
4. **Both surfaces say the same thing.** `messages` is what the agent is told; the docked panel is what the user reads. For a refusal, a connect failure and a stopped-at-confirmation run, confirm the words match. They are now two renderings of one fact, and nothing but this check holds them together.
5. **The sidebar Agent panel and the editor strip**, which QA run 23 read from code rather than on screen because the screen was locked.
6. **Geometry, by eye.** There is no visual regression net any more (no tracked goldens, by the user's instruction of 18 Dec 2026). Look at the docked panel at the shared 172 px: a run with its server lines and the fold; a transaction row with the first marked write under it; a not-sent row directly above a real run.
