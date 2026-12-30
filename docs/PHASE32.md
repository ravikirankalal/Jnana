# Phase 32: table edits run at once; Commit or Roll back ends them

Contract. **Built** (all eight steps below, 23 Dec 2026).

**Not built, of what this document says:**
- Section 5: the wall-clock check on wake. The idle limit counts on a clock
  that may stop while the Mac sleeps.
- Section 10: there is no paste of many cells in the grid, so no "312 of
  1,000" with Stop. A first change that waits for a free connection shows only
  "1 running" on the strip; it doesn't say it is waiting for a connection.

**To verify live** (PostgreSQL, MySQL/MariaDB and Oracle), none of it run yet:
the list under "Tests" below; the waiting words when another of the user's tabs
or an agent's terminal waits on a table tab's transaction; the edge buttons,
ticks and ⌥↓/⌥↑ on a long, wide table with pinned and hidden columns; and
whether the board's looks hold in the app (layout, clipping, colour).

## Decided (the user, 23 Dec 2026)

- "Edits and deletes should reflect immediately and also run immediately. And
  clicking on commit should only commit or roll back. If any of the edit fails
  in between, the whole transaction will roll back. And all of this activity
  will of course reflect in the result activity."
- The same rule for agents, code mode, the docs and these contracts: no
  waiting proposals for agents.
- Every edit needs an explicit COMMIT, on every database.
- The 5-minute idle rollback stays, with a button to extend the time.

**Base.** Both on branch `claude/busy-bohr-mwprwq`: the agent tools written
against here are those of `aa89252c` (`table_edit` adds and deletes rows,
`rows_match_sql`, `after_save`, `apply_failed`), which the boards sit on; the
card's keys are those of `640c5a2a` (`CardKeys`, `crates/ui/src/card_keys.rs`).

## What carries over from the approved boards

| Board | Behaviour kept |
|---|---|
| `table-query-bar` (built) | The query block over the output tabs |
| `saved-rows` | Colour is the kind of change (amber edit, green insert, red delete), a tick says committed; deleted rows stay, struck, no checkbox, until Done |
| `edit-flow` | No dialog on the way; counts on the strip; Table and Diff table; edge buttons and scrollbar ticks; ⌥↓/⌥↑; a guard at Commit for a delete or Production; ⌘⌫ marks, plain Delete does nothing |
| `cell-editing` | The open cell is the field; Enter, Tab, arrows, Esc, NULL, default as drawn |
| `agent-reasons` (with the user) | Each agent call's reason in the panel and, while its changes are uncommitted, above the grid |

Changed by this phase: amber, red and green now mean **run, not committed**;
"Discard" becomes **Roll back**; the Review dialog and the SQL view go.

## Words

- **Change:** one cell, row delete or row insert.
- **Action:** what one gesture or agent call does (a cell; a delete of 40 rows;
  a paste). It is the unit of a savepoint and of Undo.
- **Journal:** the tab's ordered list of actions and their state: `waiting`,
  `running`, `ran`, `not run`, `failed`. It replaces `EditSession`'s set.

## 1. When a statement runs

**Exists.** Nothing is sent until Apply; `send_edits` runs the whole plan
between BEGIN and COMMIT and refuses if a transaction is open.

**New.**
- The first change runs BEGIN (Oracle: none; its DML opens it) on the tab's
  query connection. The pool already keeps a connection with an open
  transaction with its tab (`Pin::Transaction`).
- An edit runs when its cell is left with a different value. An unchanged cell
  sends nothing. A delete runs on ⌘⌫ or the button. An insert runs when its
  row is left (selection moves to another row, or Commit), never cell by cell;
  a row lacking a NOT NULL column with no default stays `not run` and says
  which.
- One queue per tab, in order, one statement at a time. The grid shows the
  typed value at once; typing never waits.
- Before each statement, under the session's run lock, the tab checks that the
  open transaction is still the one it opened (`TxnId`); after it, again. If
  not, nothing is sent and the failure path runs. Without this a statement
  after a rollback or reconnect would open a new transaction unseen (MySQL has
  autocommit off; Oracle always).
- Commit waits for the queue to empty, then commits. A failure while it waits
  means nothing is committed.

**Risk.** A new concurrency path. The rule "one statement at a time, checked
transaction id" is what keeps it small.

## 2. What the server made of it

**Exists.** After COMMIT, `read_back` reads saved rows by key in one SELECT;
PostgreSQL inserts use RETURNING; MySQL uses the reply's AUTO_INCREMENT.

**New.** The same read, inside the transaction, after each action (one SELECT
for all its rows). The cell takes the server's value, so triggers, defaults
and rounding are seen before Commit.

**Can't.** A key the server makes and doesn't say (Oracle; MySQL without
AUTO_INCREMENT) leaves the new row locked, as today. A trigger that writes
other rows or tables is not shown in this grid. A trigger that changes the key
shows "not found".

## 3. When a statement fails

**Exists.** `send_edits` rolls back and returns the words; a COMMIT with an
unknown outcome is reported as "Rolled back. Nothing was changed.", which is
wrong.

**New.** On any failed edit Jnana sends ROLLBACK itself (needed on MySQL and
Oracle, which undo only the statement). The journal is kept: every action goes
to `not run`, the failed one to `failed` with the server's words. **Run
again** replays the journal in a new transaction. It overwrites by key, so
rows others changed meanwhile are written over (as Apply does today).

What the screen says:

| Cause | Band | Action |
|---|---|---|
| Statement refused | "Rolled back: nothing in this table is changed. Row 5003, total: {server words}. Your 6 changes are kept here, not run." | Run again |
| Idle limit | "Rolled back after 5 minutes without activity. Your 6 changes are kept here, not run." | Run again |
| Connection lost | "The connection dropped, so the server rolled back. Your 6 changes are kept here, not run." | Reconnect and run again |
| Deadlock | "The server ended a deadlock by rolling this back. Your 6 changes are kept here, not run." | Run again |
| COMMIT refused (deferred constraint) | "Commit refused and rolled back: {words}. Your changes are kept here, not run." | Run again |
| COMMIT reply lost | "The connection dropped during COMMIT. It may or may not have committed. Check the data before you run these again." | Reload; Run again asks first |

Each also offers **Forget them**. A failed cell can be retyped or undone first.

**A read that fails** (a bad filter value, a statement timeout, Esc on Load
all) aborts a PostgreSQL transaction. During an edit transaction every read
on PostgreSQL is wrapped in `SAVEPOINT` / `ROLLBACK TO`, so a read never
costs the user their edits.

**Alternative, for the user to weigh, not adopted.** A savepoint before each
action, and on failure undo only that one. The savepoints exist anyway for
Undo (below), so the added cost is nil; it changes the rule "the whole
transaction rolls back". Deadlocks, a lost connection and the idle limit still
lose everything.

## 4. Undo of a change that has run

| Way | Verdict |
|---|---|
| Reverse statement | Rejected. Triggers fire a second time; `updated_at`, audit rows and counters stay wrong; cascaded child rows don't come back; identity and computed columns refuse the insert |
| Roll back all, run the others again | Right data, but releases every lock and lets others in between |
| **Savepoint before each action; `ROLLBACK TO`, then run the later actions again** | **Chosen.** Undoes trigger effects exactly; earlier rows stay locked; the last action undoes with no replay |

Cost: one round trip per action. PostgreSQL slows other sessions' snapshots
past 64 savepoints in one transaction; an action is one gesture, so this is
rare, and a 1,000-row delete is one. MySQL keeps the row locks it took after
the savepoint; harmless here.

**What Undo can't take back:** sequence and auto-increment numbers (a row
inserted again gets a new key; the journal refers to rows by its own ids and
takes the new key from the read), autonomous transactions, and anything a
trigger sends outside the database. A replayed action can fail if others
changed a released row; that is a failure as in 3.

A row not yet run is just removed. **Roll back** ends everything.

## 5. Locks

**Exists.** The session's idle rollback (profile's Auto-rollback, 5 minutes),
counted from the last statement; `keep_open` restarts it and sends nothing.
`CommitBar` and `RollbackClock` draw it.

**New.**
- The strip says, from the first change: "Not committed: others wait for these
  rows", the time left ("Rolls back in 4:32") and **Keep open 5 min**.
- Typing in a cell and committing a cell call `keep_open` (at most every 30 s).
  Mouse movement and scrolling don't. An absent user still rolls back.
- A statement waiting on someone else's lock: after 3 s the strip says
  "Waiting for a lock held by another session" with **Stop**, which rolls
  everything back. PostgreSQL and Oracle wait for ever otherwise; MySQL gives
  up after `innodb_lock_wait_timeout` (50 s), which is a failure as in 3.
- Others waiting on *this* transaction (the user's other tab, an agent's
  terminal) show the existing "waits for your Commit" with the table tab named.
- Production: the same time limit and guard. Recommendation: nothing extra.
- Auto-rollback off: no clock; it stays open until ended.

**Sleep (built).** The deadline uses a monotonic clock, which stops while the
computer sleeps (macOS, Linux). Before every input the session also reads a
clock that goes on through sleep and that setting the wall clock does not move
(`CLOCK_MONOTONIC_RAW` on macOS, `CLOCK_BOOTTIME` on Linux), and takes the
difference off the deadline. The first tick after waking rolls back a
transaction past its limit, with the usual idle rollback; Keep open does not
revive one. Still to check by hand on a Mac: close the lid on an open
transaction for longer than the limit, open it, and see it rolled back.

## 6. Reads in the same transaction

**Exists.** The tab's runs and pages borrow the connection it holds, so they
already use the transaction once one is open.

**New.**
- Run, sort and filter keep the journal and mark the new rows by key. No
  "discard?" question. A changed row that no longer matches isn't shown; the
  line says "2 changed rows aren't in these results" (the diff table lists
  them).
- Load more: the offset counts rows the server still returns, so subtract the
  deletes that ran; overlap by the rows that may have moved; drop repeats by
  key (as today).
- MySQL (repeatable read): after the first read in the transaction, others'
  commits are not seen until it ends; the user's own changes are. The line
  says "Rows as of 14:02, your changes included". The server's setting is left
  alone (read committed fails writes under statement-based binlogging).
- PostgreSQL and Oracle (read committed): each read sees others' commits and
  the user's changes.
- Other tabs and users see the old values until Commit.

## 7. One Commit

**Exists.** The edit strip (Review, Done) and, for any open transaction, the
`CommitBar` under the output tabs.

**New.** In a table tab whose transaction the grid opened, only the strip: the
counts, the clock, **Roll back**, **Commit**, Done. `render_commit_strip`
returns nothing for that `TxnId`. The status bar and the rail keep showing an
open transaction. The guard (a delete, or Production) stays at Commit: a
delete that ran is still taken back by Roll back.

## 8. Agents

**Decided (the user).** "Agent should be able to change data on its own, just
like it can in the terminal tab, as long as it has the right permission. If it
doesn't have right permission, it asks for it, just like it does in the
terminal tab. User can either allow or always allow." Table tabs take the
terminal's rules whole, with none of their own.

**Exists (`aa89252c`).** `table_edit` leaves changes unsaved; `table_review`
opens Review and the user applies.

### The terminal's rules, in a table tab

| Terminal today | Table tab |
|---|---|
| Always allow writes: runs at once. Else the write card: Deny, and Allow with "Always allow writes" in its menu | The same, one card per `table_edit` call (`WriteCard`) |
| The card's keys (`CardKeys`): none until the user clicks it or Tabs to a button; then ↵ allows and Esc denies; Always allow has no key | The same: the table tab wraps its card in `CardKeys`, never focuses it, and draws a key's hint only while the key works |
| Read-only connection: refused | The same |
| The Allow covers the COMMIT; the agent ends its own transaction with no card | The same, with `table_commit` and `table_rollback` |
| While the **user's** transaction is open, the agent's write is held: no card, "waits for your Commit or Roll back", then evaluated again (10 minutes, one held write at a time) | The same: the strip says "RaviBot waits for your Commit" |
| The user writes into the agent's transaction: it isn't only the agent's any more; the user ends it, and the agent's next write is held | The same |
| Idle rollback, `wait_transaction`, `transaction` in every answer, leaving never commits | The same |

**The user's work can't be lost through an agent.** By the held-write rule an
agent's statement only runs in a transaction whose changes are all its own, so
its failure rolls back only its own. A call is one unit in the queue; the
user's statements wait behind it. `UserSession::agent_must_wait` already
guards the read-only case at the session; the grid's path needs the same guard
for writes, so the rule doesn't rest on the UI alone.

The other direction: the user edits on top of the agent's uncommitted changes
(marked, so they see them), and then a failure of the user's statement rolls
those back too. The agent is told, and they are its to make again.

**One difference from the terminal.** There, a failed statement leaves a MySQL
or Oracle transaction open with the earlier writes. In a table tab a failed
edit rolls the whole transaction back, the user's rule of this phase.

Kept unrun values (after a rollback) hold no transaction, so they don't hold an
agent; its edit of one of those cells is refused (`unsaved_changes`), as
`aa89252c` never changes the user's own pending values.

**The guard at Commit** (deletes, Production) is for the user's own click. An
agent's `table_commit` doesn't meet it: the card or Always allow has decided.
The user can commit, roll back or stop the agent at any time; the strip's
Commit on an agent's changes is the user's click and does meet it.

### `table_edit`

`{ file, cells?, add?, delete?, undo?, reason, wait_ms?, async? }`, rows
numbered as `aa89252c` numbers them (`new1`… for added rows). `undo` takes the
agent's own change ids.

1. The existing refusals throw, nothing run (read only, no key, bad column,
   NULL in NOT NULL, the user's own cell).
2. The user's transaction is open: held, as above.
3. Without Always allow: one write card, in the table tab, listing the changes
   by row, old → new. No transaction and no lock before Allow. If the user
   edits while it waits, Allow goes off, as on the terminal's card.
4. Runs at once, one action, one savepoint.

Answer:

```
{ step, status: "ran",                       // or "declined" | "no_answer"
  changes: [{ id: "c1", kind: "update", row: 2, key: { id: 5003 },
              before: { total: "313.60" }, after: { total: "320.00" } }],
  transaction: { open: true, changes: { you: 4, user: 0 },
                 waits_for_user: false, next: "table_commit" },
  not_run: [] }
```

`after` holds the server's values, and a new row's `key` (`null` where the
server doesn't say it).

Failure:

```
{ step, status: "failed",
  failed: { id, kind, row, column, value, error: "<server words>" },
  rolled_back: true,
  undone: [ …every change of the transaction, earlier calls' too… ],
  not_run: [ …the rest of this call… ],
  transaction: { open: false },
  message: "Everything in this transaction was rolled back; nothing is changed." }
```

### Ending: COMMIT and ROLLBACK

Two tools, `table_commit { file, reason }` and `table_rollback { file, reason }`.
Not `run`'s COMMIT aimed at the tab: `run` types into a terminal, a table tab
takes no SQL, and these names say in Activity and in `codemode.search` what
they do.

- All changes yours: runs, no card; answers `committed`, `rolled_back`,
  `commit_failed` (rolled back) or `unknown`. Otherwise not run: "this
  transaction is not only yours, so the user commits or rolls back",
  `waits_for_user: true`, `next: "wait_transaction"`.
- `wait_transaction { file }` accepts a table tab.
- An agent that leaves leaves its transaction open, the user's to end; the
  idle limit applies. Leaving never commits.
- **`table_review` is removed**, answered as `dry_run` is: "table_review no
  longer exists in Jnana: table_edit runs after the write card, and
  table_commit or table_rollback ends your own transaction. Nothing was run."

### Fields

| Today | Becomes |
|---|---|
| `pending_changes` | `uncommitted_changes`: `{id, kind, row, column, old, new, by: "you"\|"user"\|name, state: "ran"\|"running"\|"not_run"\|"unknown"}` (unknown: a lost COMMIT took it; `tab_state` lists these under `may_have_committed`) |
| `pending` (per row) | `uncommitted` |
| `unsaved_changes` in table answers and `list_tabs` | `uncommitted` (a count). The error code `unsaved_changes` stays for files |
| `table_query`'s `unsaved_changes` refusal | Goes: a query keeps the changes |
| `last_review` | `last_end`: `{end: "committed"\|"rolled_back"\|"unknown", by: "you"\|"user"\|"jnana", cause?, at, rows}` |
| `apply_failed`, `apply_unknown` | `failed` (table_edit), `commit_failed`, `unknown` (table_commit, wait_transaction) |
| `rows_match_sql` | Stays: false when a shown row no longer matches the filter or order |
| `after_save` | `after_edit`: `no_longer_match`, `may_be_out_of_order`, `not_found`, `shows_typed_values`, `cannot_edit` |
| `after_save.deleted_rows`, `rows_moved` | Go: deleted rows keep their numbers until Done |
| `after_save.new_rows` | In the `table_edit` answer (`key`) |

### Texts that become false

Each changes in the same commit as its code, never before.

**Every "only the user applies" or "an agent never applies":**
- `CLAUDE.md`, transparent agency: "and an agent never applies what the user is
  asked to decide (Review, Run it, Run anyway, a typed name)" loses "Review".
- `docs/DESIGN.md` (the same sentence) and `docs/HLD.html` (the same, and
  "its edits wait unsaved and only the user applies them, through Review", "the
  agent never applies it").
- `docs/AGENTS.md`: "only the user applies them".
- `table_edit`'s description ("only the user applies them, in Review") and
  `table_review`'s ("the user applies them in one transaction").
- `agents/table_tools.rs` and `query/table_query/agent.rs` headers ("the user
  applies them", "written only when the user applies them in Review").
- `site/index.html`: the meta description's "reviewed edits", the Edits section
  ("Edit the grid, then read the SQL before it runs", "press Review", "Apply
  runs exactly what you reviewed") and its session-log line ("not sent until
  Apply").
- `.github/workflows/release-macos.yml`: "review the exact SQL, apply in one
  transaction".
- "An agent never asks to commit" (`db/agents.rs`, `agents/tools.rs`,
  docs/AGENTS.md) stays true.

**MCP instructions** (`agents/bridge.rs`): "each write waits for the user's
Allow or Deny…" holds and now covers `table_edit`; "until you send COMMIT or
ROLLBACK" adds "(table tab: table_commit, table_rollback)". Keep under 4,000
characters.

**Tool descriptions** (`agents/table_tools.rs`):
- `table_query`: "Refused with unsaved_changes while edits wait unsaved
  (re-running would drop them): ask the user to apply or discard them in Review
  first."
- `table_read`: "its SQL and unsaved changes"; "one marked for deletion keeps
  its number until Apply"; "after an Apply these are not what sql returns now.
  Held while Review is open: wait with table_review."
- `table_edit`: "Like the user's edits they wait unsaved: only the user applies
  them, in Review (table_review). Never changes or takes back the user's own
  pending changes." and "For SQL writes use run."
- `table_review`: the whole tool.

**Code mode.** `agents/answers.rs` declares `pending`, `unsaved_changes`,
`pending_changes`, `last_review`, `after_save`, `rows_match_sql`, `table_edit`'s
`hint` and `table_review`: retype as above; add `table_commit` and
`table_rollback`. `code/host.rs` and `code/ending.rs`: a card or a held write
pauses a run (`paused`), as any write does.

**`codemode.describe("table tab")`** (the `table tab` guide in docs/AGENTS.md):
"add or delete a few rows and let the user check them before they are
written."; "**Functions.** … `table_review`"; the example's
`jnana.table_review({ file: t.handle, wait_ms: 120000 })`.
**`describe("writes")`**: "until you send COMMIT, or ROLLBACK" adds the two
table tools; "While the user has a transaction of their own open in that
terminal" reads "terminal or table tab".

**docs/AGENTS.md** elsewhere:
- "**A table tab's Review > Apply** is its own confirmation and commits its one
  transaction."
- The tool list under `user_prompt_open` naming `table_review`.
- "**`table_query`** is refused with `unsaved_changes` while the grid has
  edits; the tab itself asks "Discard N unsaved changes?" before it
  re-queries."
- "They wait unsaved, look like the user's own with the agent's mark, and only
  the user applies them." and the rest of that bullet's "After an Apply".
- "**After an Apply,** `rows_match_sql: false` with `after_save`…"
- "**`table_review`** opens Review for the user. …"
- "the table's Review" in the list of steps that wait in Jnana.
- The errors table: `unsaved_changes` "(`delete_file`, `table_query`)".

**docs/HLD.html:**
- "an agent never applies what the user is asked to decide (Review, …)"
- "Review and the Activity log show the SQL with its placeholders and bound
  values"
- "table edits wait for Review as before."
- "A failed Apply is an outcome of its own (apply_failed, or apply_unknown…)"
- "its edits wait unsaved and only the user applies them, through Review."
- "A table tab's Review > Apply commits its one transaction."
- "A save changes the grid in place. After Apply commits, …" (the paragraph)
- "a grid edit's Apply through apply_edits_for"
- "Review shows that plan… Apply (apply_edits(&plan)) runs that same plan in
  one transaction"
- "Grid edits commit at once in their own transaction… and are refused while a
  transaction is open on that connection."
- "table_review with wait_ms answers how the user's Review ended"
- "a Commit, Review, a statement handed over" (code runs that pause)
- "the reviewed plan is the one that runs" (Guarded edits)
- "row editing and review" (the Query component's row)

**docs/DESIGN.md:** "what the user is asked to decide (Review, Run it, …".
**README.md:** "Edit data, then review the exact SQL" and its paragraph
("press Review… Apply runs exactly what you reviewed") and the two Review
screenshots (the user replaces images).
**docs/AUTOMATION.md:** `grid_action`'s `edit_review`, `edit_apply`,
`edit_discard` become `edit_commit`, `edit_rollback`.
**Module headers:** `agents/table_tools.rs`, `query/table_query/agent.rs`,
`query/edit.rs`, `query/grid.rs` (the `saved` and Review lines),
`query/grid/editing.rs`, `query/grid/saved.rs`, `query/table_query.rs`,
`query/table_query/{edit_mode,saved,edit_check,views_ui}.rs`,
`query/tab/saved_rows_tests.rs`, `db/sql/edits.rs`,
`db/user/transactions.rs`, `db/user.rs` ("grid edits").

### The agent knows the tab's state before it acts

The user: "we should make sure that when a[n agent] switches to the table tab,
he knows the state of the table tab before he performs any operations on it,
because it could be in the middle of edit mode."

**One shape, `tab_state`,** in every answer and refusal about a table tab
(`open_table`, `table_read`, `table_query`, `table_mark`, `table_edit`,
`table_commit`, `table_rollback`) and on each table tab in `list_tabs`. Only
`state_version` is always there; anything empty is left out.

```
tab_state: {
  state_version: "7",
  held_by: "you" | "user" | "RaviBot",
  production: true,
  edit_mode: true,
  uncommitted: { update: { you: 2, user: 1 }, delete: { user: 2 },
                 rows: [ {row: 0, key: {id: 5001}, by: "you"}, … ], more: 12 },
  not_run: { count: 5, because: "failed" | "idle" | "disconnected" | "deadlock"
             | "commit_unknown", rows: [ … ] },
  typing: { key: {id: 5003}, column: "total" },
  running: "edit" | "query" | "load",
  query: { filters, any, sort, limit, shown: 500, more_on_server: true },
  committed_shown: { changed: 3, deleted: 2 }     // ticks and struck rows
}
```

Connection name and read-only stay in `connection_state`. The transaction stays
in `transaction`, which every such answer already carries, extended with
`status: "open" | "aborted"`, `since`, `rollback_in_s` and
`changes: {you, user, <name>}`. `rows` lists at most 20.

**Enforced by a version.** `read_file` gives `version` and `edit_file` takes
`expect_version`; the same here.

- `state_version` moves when something in the tab changes that isn't this
  agent's own call: a user's cell left with a new value, delete, insert or
  Undo; a filter, sort or limit change; commit, rollback or failure by anyone
  or by Jnana; edit mode off or Done; a reconnect; another agent's call.
  Typing in progress, scrolling, selection, the clock and rows appended by Load
  more don't move it.
- **Seen** means Jnana put that version in an answer or refusal to this agent
  session for this tab. Jnana keeps it per session and tab, so no argument is
  needed; `expect_version` overrides it, for code that holds row numbers from an
  older read. In code mode the script's own calls count, whether or not it
  returns them to the model.
- `open_table` answers with `tab_state`, so open then edit is never refused for
  nothing.

**Only what matters to the call stops it.** One version for everything would let
a user editing row 900 stop a call on row 5 for as long as they work. So a call
is stopped only if something since the seen version touches it:

| Call | Stopped by |
|---|---|
| `table_edit`, `table_mark` | A change to a row the call names; and, for rows named by number, anything that renumbers (query, sort, filter, commit of a delete, Done) |
| `table_edit`, any | A rollback or failure since it looked (what it believes is written isn't), edit mode off, a reconnect |
| `table_query` | Someone else's change of filter, sort or limit |
| `table_commit`, `table_rollback` | Any change in the transaction's contents, or its end |
| `table_read` | Never |

A user's edit of another row doesn't stop an edit: rows don't move until a
re-query, and if it opened the user's transaction the write is held by the
terminal's rule anyway.

A stopped call runs nothing, shows no card, and throws `tab_changed` ("The table
tab changed since you looked: nothing was run."), its `data` holding
`tab_state` and `changed_since: ["user edited id=5003 (total)", "sort
changed"]`. The refusal counts as seen, so the same call passes next unless
something that matters changed again. Typing never moves the version, so a busy
user can't keep an agent looping. A call on the very cell being typed in is
refused as today (`unsaved_changes`), with a hint to tell the user, not to
retry. `table_query` while the user is typing waits for the cell to be left, as
calls wait while the user is deciding.

The card is checked again at Allow: the same rules, so a card never applies to
a row that changed while it waited.

**Naming rows.** `cells`, `delete`, `undo` and `table_mark` take `row` or
`key: {column: value}`. A row number means the row as shown in the version the
agent saw. A key survives sort and filter; it must be among the rows shown, so
the user sees the change, else `bad_args` ("not among the rows shown: filter for
it first").

**For the user coming back.**
- The tab's state slot keeps its one mark, in today's order: spinner, pin (an
  open transaction), unsaved dot (kept unrun values), unseen dot (an agent
  changed or committed something while the tab wasn't in front).
- Its tooltip says it: "Not committed: 6 changes, 4 by RaviBot. Rolls back in
  4:12." / "5 changes not run." / "RaviBot committed 4 changes at 14:02."
- The strip already holds the counts, "by RaviBot" and the clock; an agent's
  line over the grid says what it did, and stays until the next edit or Done.

**Code mode and texts.** `agents/answers.rs` declares `TabState` once and every
table tool's answer uses it; `tab_changed` joins the error codes. The `table
tab` guide gains: "Every answer has tab_state. Read it before changing
anything: the user may be editing. A call throws tab_changed, running nothing,
when something it depends on changed since you looked; data says what. Name rows
by key." The instructions gain one sentence: "A table tab may be mid-edit: read
tab_state; tab_changed means look again." (within 4,000 characters).

**Tests** (headless) and **live** (each engine), for a second agent call after:
the user in edit mode with changes (same row, another row); typing (same cell,
another); a failure with kept values; an open transaction (user's, agent's,
mixed); a filter or sort changed; Done; an idle rollback while the card waits;
another agent holding the tab (`connection_busy`, with `held_by`); and
open → edit → commit with nothing in between, never refused.

**The same gap elsewhere** (not designed here). Terminal and query tab answers
carry `connection_state {name, state, why?, read_only, …}` and `transaction
{open, writes, rows_changed, opened_by, waits_for_user, …}`. Neither carries:

- Production;
- the current schema or database, so a user's `SET search_path` or `USE` changes
  what an agent's unqualified SQL hits, unsaid;
- since when the transaction is open and when it rolls back;
- whose statements are in it, beyond `opened_by`;
- what changed since the agent last looked, and no version guards `run`
  (`edit_file` alone has one);
- in a terminal, whether the user is typing at the prompt; in a query tab,
  `read_file` says `user_typing` but `run_file`'s answer doesn't.

## 9. Activity and history

**Exists.** Apply's BEGIN, statements with values and COMMIT appear in Activity,
tagged with the tab, and are kept out of History. `ActivityRunRow` can mark a
run "rolled back" after the fact.

**New.** The same, row by row as it happens: BEGIN; each statement with its
values, who made it (the user, or the agent and its reason), rows changed and
time; Undo as "Undone: …" with any replay; COMMIT or ROLLBACK and why. Runs of
a rolled-back transaction are marked. A batch is one row ("DELETE · 1,000
rows"). Savepoint statements are not listed. History is unchanged.

## 10. Speed

- The grid never waits: a queued cell shows its value, muted, until its answer,
  with a still clock by the row number.
- **Nothing animates per frame** while an edit, a lock wait or a commit goes on:
  no spinner in the grid or the strip, no `loading` button ("Committing…" is
  disabled and still). An edit can wait minutes on a lock, and one spinner
  redraws the whole window every frame (93% CPU measured on a board, debug).
  The rollback clock ticks once a second and redraws only itself (its own
  view). The rail's mark already shows that something runs.
- A single edit costs three round trips (savepoint, statement, read). At 50 ms
  that is 150 ms behind the typing, never in front of it.
- A 1,000-row delete is one action: `DELETE … WHERE key IN (…)` in chunks of
  1,000 (Oracle's limit; OR groups for composite keys), the count checked. A
  paste of updates is a statement per row; the strip shows "312 of 1,000" with
  Stop, which rolls back. Reads are batched.
- One held connection per table tab being edited, up to the idle limit. When
  all are busy the first change waits in line, `not run`, and says so.
- Read-only connections and tables without a primary key: editing is off, as
  today.

## 11. Ways out

| Event | What happens |
|---|---|
| Close tab, leave edit mode, Done | Asks: "Commit 6 changes…?" Commit, Roll back, Keep editing |
| Quit, close window | The existing question, "6 changes ran but aren't committed: they roll back" |
| Disconnect | The existing line: the open transaction rolls back |
| Crash, power | The server rolls back; unrun typed values are lost (not written to disk) |
| Sleep | See 5 |
| Kept unrun values | Closing asks: Forget them, or Keep editing |

## Tests

Headless, through public behaviour, with a stand-in session: a cell left
unchanged sends nothing; order of statements; insert waits for its row;
failure keeps every value and marks one; a changed `TxnId` stops the queue;
Commit waits for the queue and doesn't commit after a failure; Undo of last
and of an earlier action; one bar, not two; Run keeps marks by key; the
agent's card and Always allow, a held write, `table_commit` alone and in a
mixed transaction, the removed tool; texts (instructions length, guides,
declared answers).

Live, on PostgreSQL, MySQL/MariaDB and Oracle each: trigger and rounding shown
before Commit; a constraint failure leaves the table as it was; Undo of a
delete with a cascade and an audit trigger; a deadlock; a lock held by another
session, then Stop; idle rollback and Keep open; a killed session; a killed
session during COMMIT; a deferred constraint (PostgreSQL, Oracle); paging
after deletes and inserts; a failed read mid-edit (PostgreSQL); composite key;
server-made key; 1,000-row delete and paste; MySQL snapshot reading.

## Order of building (each step works on its own)

1. db: the edit transaction on a session (begin, one step with read-back,
   transaction-id check, rollback on failure, commit). Fixes the unknown-COMMIT
   wording.
2. query: the journal and queue for cell edits; strip with Roll back and
   Commit; bands; no second CommitBar; Review goes. Run still asks first.
3. Deletes and inserts, batched.
4. Savepoints and Undo; the read guard.
5. Run, sort, filter and Load more keep the changes.
6. Clock, Keep open on typing, lock-wait words, wake check, ways out.
7. Agents: held writes, card, `tab_state` and `state_version`, `table_edit`,
   `table_commit`, `table_rollback`, the removals, code mode, texts. Until this step an agent's `table_edit` is refused with a sentence
   saying so, never left half-true.
8. Edge buttons, scrollbar ticks, ⌥↓/⌥↑.

Steps 1 to 3 and 7 release together: the docs can't be half true.

## Question for the user

**A failure: everything, or only that change?** Recommendation: everything, as
you said, with the typed values kept and **Run again**. Savepoints, which Undo
uses, would allow "only that change" at no extra cost; a lost connection, a
deadlock or the idle limit would still lose everything. With "everything",
Undo still works on changes that ran.

No question about agents: the terminal's rules keep an agent out of your
transaction.
