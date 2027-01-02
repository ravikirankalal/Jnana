# Cases: whose transaction it is, and what a file holds

**What this is for.** The two places where a fault costs the most: an agent in the user's transaction, and the user's typed text. Each row is one case with its one right outcome, and each row is a test. The outcome follows the user's rules: what an agent does is seen and told truthfully, in doubt a transaction is the user's, and typed text is never lost.

**Who adds rows.** Whoever finds a fault adds its row, before the cure. Whoever changes a rule here changes the row first, in the same branch. A builder who writes the test updates **Today**. A row is never removed because it is rare. Numbers are never used again.

**Where a test belongs**

| Level | Meaning |
|---|---|
| **S** | a real session, in `crates/db/tests/live.rs`, on PostgreSQL, MySQL, MariaDB and Oracle unless the row names fewer |
| **A** | a real session through the agent's own tools, in `crates/app/tests`. Rows marked **A, then S** move to S once the session itself refuses (#267) |
| **F** | a real file, in `crates/query/src/tab/ui_tests.rs`, `crates/scripts` or `crates/app/tests` |
| **W** | a real file with the watcher running: the report itself is part of the case |

**Today**

| Word | Meaning |
|---|---|
| **real** | a test at that level passes |
| **part** | a real test covers some of it; the row says what is missing |
| **imitated** | only a simulated session or a report made by hand: it proves the words, not the app |
| **none** | no test found |
| **FAILS** | wrong today, with its issue; by reading, unless a test is named |

States were filled in on 2 January 2027 (alpha.40) by reading the tests, not by running them. `?` marks what only the user can decide; the questions are at the end.

---

## A. Whose transaction is open, and what an agent may do in it

**Three outcomes stand for the usual answers:**
- **Shared:** in a **terminal** you and agents work in one transaction (#282, decided by the user on 2 January 2027). An agent's reads and writes run in it; its writes ask as always. What would **end** it goes through one of three doors:

| Door | What goes through it | With something of yours in it | With nothing of yours in it |
|---|---|---|---|
| **Saves** | COMMIT, and everything that commits by itself | "Always allow": at once. Else a card that shows what would be saved, yours included | as in its own |
| **Loses** | ROLLBACK, ROLLBACK TO before a change of yours, `wait_transaction` with rollback | always a card that says what would be lost, also with "Always allow" | as in its own |
| **Can't tell** | what may hide a COMMIT or ROLLBACK, such as a procedure | as **Saves** (the user, ?5): "Always allow" is enough. Else a card that says that Jnana can't see what it does | as in its own |

The menu on a card says **Always allow writes and commits**, and that is what "Always allow" means here. An agent that was allowed before commits were part of it is asked once more before it ends something of yours (T104). An explicit ROLLBACK always asks.

- **Yours:** in a **file or table tab**, as before. The agent's reads, writes, ROLLBACK and closing are refused, nothing is sent, and it is told that the transaction is the user's. Its COMMIT waits for the user.
- **Its own:** the agent's reads, writes, COMMIT and ROLLBACK run, and are told as its own.

**Something of yours** is a change or a lock of yours that ending the transaction would save or lose: a write (also of 0 rows), a write that couldn't be counted, rows or tables you locked, a setting of yours on PostgreSQL (a ROLLBACK undoes it), and a transaction found open. In doubt it is there. **Nothing of yours** is a `BEGIN` alone, and a SELECT that calls nothing that could write.

**What stays absolute:** your changes are never lost and never saved against these rules, and nobody is told anything untrue about them.

In A1 and A2, **yours** means for a terminal: shared, with something of yours in it where the row has a change or lock of yours.

### A1. Who opened it

| Id | Case | Right outcome | Level | Today |
|---|---|---|---|---|
| T01 | You type `BEGIN` / `START TRANSACTION`, nothing else | yours | S, not Oracle | **real** on PostgreSQL and one MySQL kind: `live_the_session_says_whose_statement_opened_the_transaction` |
| T02 | Your write opens it, with no `BEGIN` typed | yours | S | **part**: Oracle in `live_the_persons_change_in_an_agents_terminal_is_never_missed`; on the others that test begins first |
| T03 | Your write is hidden: a function in a SELECT, a CALL or block, also one that fails half way | yours, as a change of yours | S | **real**: `live_a_hidden_or_half_done_write_of_the_persons_counts_as_their_change`, `live_the_persons_change_in_an_agents_terminal_is_never_missed` |
| T04 | You run `SET @x = f()` and `f` writes | yours | S, MySQL and MariaDB | **part**: `live_mysql_a_transaction_a_set_opens_is_seen_and_left_alone` sees it open, never asks whose it is |
| T05 | You run `SET @x = (SELECT …)` or `SELECT … INTO @x` | yours, until you end it | S, MySQL and MariaDB | **none** |
| T06 | You load rows with `\copy` / `LOAD` | yours, as a change of yours | S | **part**: `live_t06_rows_you_copy_in_are_yours`, `\copy` only |
| T07 | You lock rows with `SELECT … FOR UPDATE` on Oracle | yours | S, Oracle | **part**: `live_t07_oracle_rows_you_lock_are_a_transaction_of_yours`, not run yet |
| T08 | The same on PostgreSQL or MySQL without `BEGIN` | nothing stays open, and the locks are gone at once; no note (the user, ?1) | S, not Oracle | **none** |
| T09 | You change a setting from the settings sheet: no statement typed, no block | opens nothing; in the agent's own transaction it stays the agent's | A | **none** |
| T10 | The agent types `BEGIN` in its own terminal | its own | S, not Oracle | **real** on PostgreSQL and one MySQL kind: as T01 |
| T11 | The agent's write opens it, with no `BEGIN` typed | its own | S | **part**: the live test of T03 shows it is no change of yours, never that it is the agent's |
| T12 | The agent sends `COMMIT AND CHAIN` (MySQL, PostgreSQL), or DDL that commits, in its own | the next one is its own too | S | **none** |
| T13 | The agent types `BEGIN` as a guest in your terminal, and goes on in its next call | its own, as long as you change nothing in it | A | **FAILS** #267: told that it is the user's |
| T14 | Jnana began it for a statement that then failed, or only read | ended at once; nothing stays open, for you or the agent | S | **part**: `a_mistyped_statement_leaves_no_transaction_behind` (PostgreSQL), `live_mariadb_a_program_that_only_reads_leaves_nothing_to_commit` |
| T15 | One that nobody saw open is found right before the agent's statement | yours, what it holds isn't known. In a terminal the statement runs in it, and ending it takes a card that says so; in a file or table tab it is not sent and the agent is told | S, MySQL and MariaDB | **none** |
| T16 | The same while the server left a ping unanswered | as T15, asked again once it answers | S, MySQL and MariaDB | **FAILS** #267: the agent's statement counts as the opener |
| T17 | A table tab's edit opens it, yours or the agent's | whose edit it was; no agent edits, commits or undoes on top of yours | S | **real**: `live_edit_transaction` |

### A2. Who ran something in it since

| Id | Case | Right outcome | Level | Today |
|---|---|---|---|---|
| T18 | Yours, and an agent's statement got into it somehow | still yours | S | **real**: as T03 |
| T19 | The agent's, then a write of yours | yours | S | **real**: as T03 |
| T20 | The agent's, then only a SELECT of yours, in a terminal | shared, nothing of yours in it: the agent commits it as its own (#282). The server's "this transaction wrote" is the transaction's and marks nobody who only reads after another's write, or after a write that failed | S | **part**: `live_t20_a_read_after_anothers_write_is_no_change`, not run yet; `a_statement_of_the_users_takes_the_agents_transaction` holds the old rule |
| T21 | The same in a file tab | yours | A, then S | **imitated**: `a_select_of_the_users_takes_a_file_tabs_transaction` |
| T22 | The agent's edits in a table tab, and you undo one | yours | A | **imitated**: `an_agent_undoes_nothing_beside_the_users_changes` |
| T23 | The agent's, then a statement of yours that fails | file tab: yours. Terminal: on PostgreSQL the transaction has failed, the agent is told that your statement broke it, and only ROLLBACK works; elsewhere nothing of yours is in it, unless the statement was a CALL that may have written (#282) | S | **none** |
| T24 | Your write, then the agent rolls back to a savepoint it set after it | still yours | S | **real**: as T03 |
| T25 | The agent's, then your write, and you roll back to a savepoint set before it | file tab: still yours. Terminal: nothing of yours is left in it, unless a write of yours couldn't be counted (#282) | S | **none** |
| T26 | Yours ended, then the agent opens the next | its own | S | **real**: as T03 |
| T27 | The terminal is cleared while the agent's is open | nothing changes: its own | A | **FAILS** #225: told that it is the user's |
| T28 | File tab: the agent's run opened nothing, then you press **Replay settings**, which opens one | yours | A, then S | **FAILS** #267: counts as the agent's |

### A3. What an agent may do while something of yours is in it

T29 to T37 are about a terminal, changed by #282; T38 and T39 keep files and table tabs apart. "Old rule" names a test that holds what was right before #282: it is rewritten with its row, never just changed to pass.

| Id | The agent… | Right outcome | Level | Today |
|---|---|---|---|---|
| T29 | reads, in your terminal or its own | runs; your change stays open and untouched, also when the read fails (A6) | S | **none**; old rule: `an_agent_ends_nothing_of_the_users_transaction` |
| T30 | writes | asks as any write; Allow or "Always allow" runs it inside the same transaction and saves nothing. The card says that it joins your open transaction, and on MySQL and MariaDB in one line that a deadlock there can undo your changes too | S | **none**; old rule: as T29 |
| T31 | sends COMMIT, alone or last | "Always allow": goes at once, yours with it, and both are told what was saved. Else the card; until Allow nothing is saved, and the agent hears "waits", never "done" | S | **part**: the door in the session, `live_t29_t31_t33_t77_the_doors`, not run yet; no card, and the app still refuses every send; old rule: `an_agents_commit_waits_when_the_user_wrote_too` |
| T32 | sends COMMIT in the middle or at the end of an input with writes | one card for the whole input, before anything of it is sent: what it writes, and that it saves yours too. A failing statement before the COMMIT stops the input, and the COMMIT isn't sent | S | **part**: the permission holds through the card's own writes, `live_t32_a_permission_outlives_the_agents_own_writes`, not run yet; old rule: `confirm_commits_holds_the_agent_s_commit` |
| T33 | sends ROLLBACK | always a card that says what would be lost; Deny leaves everything as it was | S | **part**: as T31, refused where the card will be |
| T34 | sends what may hide an end: T72, T73 | the door "can't tell": with "Always allow" it runs, else a card | S | **none**; old rule: as T29 |
| T35 | calls `wait_transaction` with `rollback: true` | the same card as T33, judged once what you run has answered | A | **part**: the session refuses it (`UserSession::rollback_for`), `live_t35_an_agents_rollback_waits_for_what_you_run_and_is_refused`, not run yet; the app doesn't ask it yet; old rule: as T29 |
| T36 | closes the terminal, also with `force` | refused, no card: the terminal is where your change can be seen and ended. The agent is told to COMMIT or ROLLBACK first, each through its door | A | **imitated**: `an_agent_cannot_force_close_over_the_persons_open_change` |
| T37 | calls `stop` while your statement runs | your statement goes on, and the agent is told so | A | **imitated**: `an_agents_stop_leaves_the_persons_statement_running` |
| T38 | runs a file, or one statement of it, in a file tab with a transaction of yours | refused, with its line in Activity | A, then S | **imitated**: `a_file_run_sends_nothing_into_the_users_transaction` |
| T39 | edits, commits or undoes in a table tab | waits or is refused with no card; never ends yours | A | **imitated** through the tools: `the_users_transaction_is_the_users` (the session itself: T17) |
| T40 | disconnects, or you release it | the transaction stays open, its changes and yours in it; its waiting card closes as not answered | A | **none** |
| T41 | is another agent than the one whose changes are in it | nothing of yours in it: may commit or roll it back (the user, ?2), and the first agent is told who did. Something of yours: the doors, as for any agent | S | **none** |

### A4. What an agent may do in its own

| Id | Case | Right outcome | Level | Today |
|---|---|---|---|---|
| T42 | `BEGIN`, a write and `COMMIT`, each in its own call, in its own terminal | runs; the row is there for another session; told as committed by the agent | A | **imitated**: `an_agents_own_commit_runs_without_asking` |
| T43 | A savepoint and ROLLBACK TO it, then COMMIT | as T42, without what was rolled back | A | **none** |
| T44 | `BEGIN; …; COMMIT` in one input, as a guest in your terminal, nothing open | runs, committed | A | **none** |
| T45 | Its file run and its table edits, then its COMMIT | as T42 | A | **imitated**: `an_allowed_edit_runs_and_the_agent_commits_it` |

### A5. When it changes

| Id | When | Right outcome | Level | Today |
|---|---|---|---|---|
| T46 | You open one during the agent's preview pause | file tab: refused right before the send. Terminal: the statement runs in it, judged by the doors as it is sent, not as the pause began (#282) | S | **none**; old rule: as T29 |
| T47 | You open one while the agent's write card waits, then press Allow | file tab: not sent, and the answer says why. Terminal: the write runs in it, for it saves nothing; an input that also ends it is not sent and its card shows the new state (T84) (#282) | S | **none** |
| T48 | You open one between two parts of the agent's file run | the rest is not sent and is listed as not run | A, then S | **none** |
| T49 | You roll back while the agent's next write waits behind it | that write is not sent, also where it builds on your changes and its own together | S | **part**: PostgreSQL only, `live_a_run_that_builds_on_a_rolled_back_transaction_is_not_sent` |
| T50 | You roll back the agent's between two of its calls | its next write or COMMIT is refused once and told; a read goes | A | **imitated**: `a_commit_after_a_rollback_behind_the_agent_is_refused_once`, `a_read_goes_through_and_the_next_write_does_not` |
| T51 | You stop the agent's statement | its transaction stays open and its own; it is told who stopped it | A | **none** |
| T52 | The agent's statement fails on PostgreSQL | its own, failed: only ROLLBACK works, and it is told so | A | **imitated**: `an_aborted_transaction_says_only_rollback_works` |
| T53 | The agent's read is stopped, and the stop hits the ROLLBACK after it | nothing stays open | S, MySQL and MariaDB | **FAILS** #266: then refused as the user's |
| T54 | `SET @x = (SELECT …)` on a read-only connection | nothing stays open | S, MySQL and MariaDB | **FAILS** #266 |
| T55 | The session is lost with yours open | you are told what was rolled back, and no run of an agent's takes that away | A | **part**: the loss is real in `live_keep_alive_marks_lost`; the words only in `a_lost_transaction_says_what_the_server_undid` |
| T56 | The session is lost with the agent's open | its next write is refused once and told | A | **none** |
| T57 | The agent reconnects, and the session with yours still answers | left as it is | S | **real**: `an_agents_reconnect_never_replaces_a_session_that_answers` |
| T58 | The server falls silent with yours open | kept; nothing is given up unasked | S | **real**: `a_silent_server_never_costs_an_open_change_postgres`, `…_mysql`, `…_oracle` |
| T59 | The idle time runs out | rolled back by Jnana, and both are told who did it | A | **imitated**: `an_idle_rollback_is_told_as_jnanas` |
| T60 | A COMMIT is cut off, stopped, or answered with ROLLBACK | never told as committed, nor as rolled back where that isn't known | S | **real**: `live_a_late_cancel_never_loses_a_commit_silently`, `live_a_commit_answered_with_rollback_is_never_committed`, `live_mysql_a_stopped_commit_is_never_said_to_be_rolled_back` |
| T61 | One with both your writes and the agent's is rolled back | the agent hears its own number, or none | A | **FAILS** #212: yours are counted too |
| T62 | You close or quit over one with nothing counted on MySQL | asks, and says that it isn't known | A | **imitated**: `quitting_over_a_mysql_transaction_with_nothing_counted_asks` |

### A6. An agent's statement fails in a shared transaction (#282)

On PostgreSQL one failing statement breaks the whole transaction. So Jnana sets a savepoint of its own before each statement an agent sends into a transaction that isn't all that agent's own, reads too, and goes back to it after a failure. It is released after a success, so it never piles up and never covers a savepoint of yours. That is two short extra trips for each statement, and none in the agent's own.

| Id | Case | Right outcome | Level | Today |
|---|---|---|---|---|
| T63 | A read or write of the agent's fails on PostgreSQL | only that statement is undone; yours stays open and a write of yours after it works. The agent gets the server's error, and that the transaction goes on. Not after a conflict with another session (SQLSTATE 40001, SERIALIZABLE and REPEATABLE READ): going back works, and the COMMIT may still fail and lose everything, so that is what is said. You see the failed block, nothing else | S, PostgreSQL | **part**: `live_t63_t64_t65_postgres_an_agents_failure_costs_only_itself`, `live_t63_a_conflict_is_not_told_as_going_on`, `live_t63_an_error_past_the_row_limit_is_a_failure` (an error among the rows dropped past the limit is the statement's failure all the same), not run yet |
| T64 | The same where you typed only `BEGIN`, or your last statement was a read | as T63: your transaction isn't broken either | S, PostgreSQL | **part**: as T63 |
| T65 | The agent sends SAVEPOINT, RELEASE or ROLLBACK TO itself | works as typed. Releasing Jnana's savepoint would take the agent's along, and its ROLLBACK TO takes Jnana's away: after a success none of these three is followed by a release | S, PostgreSQL | **part**: as T63 |
| T66 | The agent names a savepoint as one of yours is named, or releases one of yours | not sent, told to take another name: on MySQL and Oracle it would move yours (on PostgreSQL it would shadow it, yours being kept under the new one), and a release would take your way back. MySQL and MariaDB take names without regard to case; so does Jnana everywhere, quoted ones too | S | **part**: `live_t66_an_agent_cannot_move_or_release_your_savepoint`, `live_t66_your_savepoint_before_any_write`, not run yet |
| T67 | The agent sends what PostgreSQL refuses in a transaction: VACUUM, CREATE INDEX CONCURRENTLY, CREATE DATABASE | not sent; told that it needs the open transaction ended first, and whose changes are in it | S, PostgreSQL | **none** |
| T68 | Going back to Jnana's savepoint fails, is not answered, or the connection is lost in between | never told that yours is kept: told as lost, or as not known until the server answers | S, PostgreSQL | **none** |
| T69 | You stop the agent's statement | only that statement ends; yours stays open, on every server | S | **part**: `live_t69_stopping_an_agents_statement_keeps_yours` (PostgreSQL, MySQL), not run yet |
| T70 | MySQL: the server picks the agent's write as the victim of a deadlock | the server has rolled back **everything**, yours too, and no savepoint helps. Told at once and in front, to you: "MySQL rolled back the whole transaction because of a deadlock in RaviBot's UPDATE: your 2 changes are lost", with your statements listed to run again; to the agent: everything is gone, whose it was, nothing is to be committed. Agents may write there all the same (the user, ?4) | S, MySQL and MariaDB | **part**: `live_t70_a_deadlock_of_an_agents_write_says_what_you_lost`, not run yet: the words come with the statement's error, and the session keeps what was lost for the line in front, which isn't drawn |
| T71 | Other failures: MySQL lock wait ran out; an Oracle statement or block fails; Oracle deadlock | only that statement is undone, yours stays. On MySQL the server is asked whether one is still open, as a server setting can make it roll back everything; gone is told as T70. A CALL that fails half way on MySQL may have left changes: told so. MariaDB's 1020 "Record has changed since last read" (`innodb_snapshot_isolation`, also a `SELECT … FOR UPDATE`) does roll back everything, savepoints too, as a deadlock does (#284): for your own statements as well, said with your statements to run again | S, not PostgreSQL | **part**: the half-failed CALL, `live_t71_t72_an_agents_call_that_fails_half_way`, and 1020, `live_284_mariadb_a_changed_row_rolls_back_all_and_is_said`, not run yet |
| T106 | A statement whose rows run past the row limit writes: `UPDATE … RETURNING`, a SELECT of a function that writes (#286) | read to its end, never cancelled: what is shown as done is done. Only a read that calls nothing that could write is cancelled at the limit, and an error Jnana's own cancel didn't cause is the statement's | S | **part**: PostgreSQL, `live_286_a_write_cut_at_the_row_limit_stays_done`, not run yet |

### A7. What ends it, whatever it is called (#282)

| Id | The agent sends, with something of yours in it | Right outcome | Level | Today |
|---|---|---|---|---|
| T72 | MySQL, MariaDB: a CALL, EXECUTE of a prepared statement, `BEGIN NOT ATOMIC`, an executable comment. Oracle: a PL/SQL block, CALL, EXEC | the door "can't tell". "Always allow": it runs at once. Else a card: "This may commit or roll back your 2 changes; Jnana can't see what it does." Either way the server is asked afterwards: if it ended the transaction, you are told at once and in front, with your statements listed, and whether they were saved or lost only where that is known | S, not PostgreSQL | **part**: the door, as T71; the session keeps that it ended, with your statements; nothing is drawn. One that ends it and writes on, leaving another open: `live_t72_a_procedure_that_commits_and_writes_on_is_seen`, not run yet |
| T73 | PostgreSQL: a DO block or CALL | no such card: inside a transaction the server refuses a COMMIT or ROLLBACK in it, and T63 catches the error | S, PostgreSQL | **none** |
| T74 | A function in a SELECT, on any server | no end can hide there; whether it wrote may be unknown, which changes what the transaction holds, not the door | S | **none** |
| T75 | MySQL, Oracle: DDL, TRUNCATE, RENAME, GRANT, ANALYZE TABLE, LOCK TABLES, SET PASSWORD and the rest of the one list (`implicit_commit`) | the door "saves", and one card for both: what it does, and that it first saves yours. It saves them even when the statement itself then fails (the table exists, a right is missing, a LOCK TABLES or ALTER waits in vain): told as saved, never as still open. Some of the list commit nothing (UNLOCK TABLES with nothing locked, CACHE INDEX and LOAD INDEX on MariaDB, a private temporary table on Oracle): one card too many there. What an executable comment does depends on the server and its version | S, not PostgreSQL | **part**: the failed one on MySQL, `live_t75_a_failed_statement_that_commits_has_saved_your_rows`, not run yet |
| T76 | PostgreSQL: DDL, TRUNCATE | a write like any: waits for COMMIT, ends nothing | S, PostgreSQL | **none** |
| T77 | `BEGIN` / `START TRANSACTION` | PostgreSQL: the server only warns; nothing ends, and the agent is told that it goes on in the open one. MySQL: it would be a COMMIT. **Not sent**, also with "Always allow"; the agent is told that one is open and that it goes on in it (?6). The same for what sets how a shared transaction or your next ones run, also with nothing of yours in it yet: `BEGIN READ ONLY` (on PostgreSQL your later writes would fail), `SET TRANSACTION`, `SET SESSION CHARACTERISTICS` | S, not Oracle | **part**: `live_t29_t31_t33_t77_the_doors`, `live_t77_an_agent_doesnt_set_how_your_transaction_runs`, not run yet |
| T78 | `BEGIN; UPDATE …; COMMIT` in one input | the COMMIT is over yours too: T32, never taken for the agent's own because it typed `BEGIN` | S, not Oracle | **none** |
| T79 | `COMMIT AND CHAIN`, `END`; `ROLLBACK AND CHAIN`, `ABORT`; PostgreSQL's `PREPARE TRANSACTION` | the first two by "saves", the next two by "loses", the last always a card: it sets your changes aside, neither saved nor lost | S | **none** |
| T80 | `SET autocommit = 1` on MySQL; an executable comment that says what it does | the first commits what is open: "saves"; `/*! COMMIT */` by "saves"; `/*! ROLLBACK */` by "loses", for it is an explicit ROLLBACK, whatever the server's version makes of it; one that can't be read by "can't tell". Your `SET @id = f()` is a change of yours, not counted | S, MySQL and MariaDB | **part**: `live_t80_what_mysql_ends_a_transaction_by`, not run yet |
| T81 | SHUTDOWN, or a KILL that may be of this connection: any but KILL QUERY and one of a plainly written other id | the door "loses" | S, MySQL and MariaDB | **part**: `live_t81_an_agents_kill_is_the_loses_door`, not run yet |
| T82 | COMMIT, and the server refuses it for a deferred rule that the agent's own change breaks | your changes aren't lost with it: before such a COMMIT the deferred rules are checked inside the transaction (`SET CONSTRAINTS ALL IMMEDIATE`, behind a savepoint that is gone back to either way: a failure breaks a PostgreSQL transaction, and rules left immediate would refuse your next deferred row). Broken: no COMMIT is sent, the transaction stays open, both are told which rule | S, PostgreSQL and Oracle | **part**: `live_t82_a_deferred_rule_costs_you_nothing` (PostgreSQL, Oracle), not run yet; only the agent is told |
| T83 | COMMIT, and it still fails or isn't answered | never "saved". Rolled back by the server: told to you in front as T70. Not known: told as not known | S | **none** |

### A8. Between the card and Allow (#282)

The card is for what it showed. The session keeps a count that moves with each change, and the permission carries the count it was given for. Both are compared right before the send, under the run lock. What the allowed agent changes with the other statements on the card doesn't spend it, so a card for `UPDATE …; COMMIT` holds for both (T32). The permission is for that door and that statement, once: a card for a COMMIT lets no ROLLBACK through, and no second COMMIT (`live_t84_a_word_is_for_one_statement_once`).

| Id | While a card of a door waits | Right outcome | Level | Today |
|---|---|---|---|---|
| T84 | You, or another agent, change something in the transaction | Allow for the old card sends nothing. The card shows the new content with "Changed since you were asked" and waits for a new press; a press in the moment of the change doesn't count | S | **part**: the count in the session, `live_t84_t88_a_permission_is_good_for_what_was_seen`, not run yet; no card |
| T85 | You commit it yourself | the card closes; the agent is told that you committed, its changes too, and sends nothing | A | **none** |
| T86 | You roll it back, or the idle time runs out | the card closes; the agent is told that its changes are gone. A COMMIT card never ends up committing a later transaction | S | **none** |
| T87 | The connection is lost | as T86, and you are told what was lost | A | **none** |
| T88 | You only read, scroll, or type without running | the card stays as it is | A | **part**: a read leaves the count, as T84 |
| T89 | You turn "Always allow" on or off | on: the waiting card still waits for you. Off: a COMMIT not yet sent asks | A | **none** |
| T90 | Deny, or nobody answers | nothing sent, the transaction stays open with everything in it, the agent hears which of the two | A | **none** |
| T91 | The terminal was busy with your statement when the agent's COMMIT came | the agent is told that your statement runs; nothing of its is kept to go later unasked | A | **none** |

### A9. Savepoints (#282)

What counts is what would be lost, not who set the savepoint.

| Id | Case | Right outcome | Level | Today |
|---|---|---|---|---|
| T92 | The agent goes back to a savepoint, and only its own changes came after it | goes, as in its own; yours before it stay | S | **part**: `live_t92_t93_a_savepoint_with_something_of_yours_behind_it`, not run yet |
| T93 | The agent goes back to a savepoint, and a change of yours came after it | the door "loses", and the card names only that part | S | **part**: as T92; the card's data lists all of yours, not that part alone |
| T94 | You go back to a savepoint, and changes of the agent's came after it | goes; the agent is told once that they are gone, and its next write that builds on them isn't sent | S | **none** |
| T95 | The same, and it can't be told whose uncounted write came after it | taken as yours | S | **none** |

### A10. What you and the agent read (#282)

| Id | Where | Right outcome | Level | Today |
|---|---|---|---|---|
| T96 | The bar, with changes of both | "3 changes: 2 yours, 1 RaviBot's"; uncounted ones are said beside it, never as a number; locks are said as locks | A | **none** |
| T97 | The bar, a SELECT of yours with `count(*)` in the agent's transaction on MySQL | nothing of yours. Today any `(` in a SELECT counts as a possible write on MySQL, which would raise a card on a normal day | S, MySQL and MariaDB | **part**: `live_t97_your_count_in_the_agents_raises_no_door`, not run yet; no bar |
| T98 | The card of a door | the verb as sent, the connection (Production in its colour, no other rule), each change with its author, yours first, and how many more. The menu offers "Always allow writes and commits" on a card of "saves" and "can't tell", never on one of "loses", as it wouldn't cover that | A | **none** |
| T99 | Blocks and Activity | each statement under who ran it. The end says who ended it and by what right: "RaviBot committed it · you allowed it", "· Always allow"; a card's Allow never makes it "you committed" | A | **none** |
| T100 | The agent's answers and news | its own changes and yours counted apart, what ended them and who; "done" only for what is saved | A | **none**; also #212 |
| T101 | An agent's COMMIT went at once by "Always allow" with yours in it | you are told without asking: a line in the terminal and in Activity, "RaviBot committed 3 changes, 2 of them yours" | A | **none** |
| T102 | You close, disconnect or quit, or the idle time runs out, with changes of both | asked and told as today, with both counts; an agent's statement starts the idle time again, as yours does | A | **none** |
| T103 | An agent limited to reading, in a transaction that can write | refused as today: on that session the server can't be held to reading | S | **none** |
| T104 | An agent allowed by "Always allow writes" from before commits were part of it sends a COMMIT, or what may hide one, over something of yours | asked once more, with a card that says that "Always allow" would now cover commits too. Its writes go on without a card. Allow: this once; "Always allow writes and commits": from now on; Deny: asked again the next time | A | **none** |
| T105 | The same, kept over a restart and read by an older Jnana | the old permission never widens by itself: what isn't known to cover commits doesn't | F | **part**: `an_old_always_allow_covers_no_commit`, not run yet; nothing asks "once more" yet (T104) |

---

## B. What a file holds, and what its tab does

**Asks** means: the bar with **Reload** and **Keep mine** is up, nothing is written, the tab keeps its text, and the status is not "Saved".

In the F rows the file is real and the report of its change is made by hand. That is right for the outcome. Where the report itself was the fault, the row is W.

### B1. The tab holds what the file held: nothing typed

| Id | Event | Right outcome | Level | Today |
|---|---|---|---|---|
| F01 | Another program writes a new text | the tab takes it quietly, Saved, no bar | F | **real**: `a_change_on_disk_without_edits_reloads_quietly` |
| F02 | A branch away and back | as F01, both times | W | **real**, not yet run: `f02_a_branch_away_and_back_is_taken_both_times` |
| F03 | Deleted and made anew at once | as F01; never called gone | W | **real**, not yet run: `f03_a_file_made_anew_at_once_is_never_called_gone` |
| F04 | The file goes | text stays, "File deleted or moved", closing asks, nothing brings it back unasked | F | **real**: `a_deleted_file_s_text_is_never_lost_nor_brought_back_unasked` |
| F05 | Back from gone with the same text | Saved, no bar | W | **real**, not yet run: `f05_back_from_gone_with_the_same_text_is_saved` |
| F06 | Back from gone with another text, also one this tab held before | taken quietly, Saved, no bar (#279). While the file is gone the tab reads unsaved, but its text was saved before the file went, so nothing of yours is asked about | W | **real**, not yet run: `f06_back_from_gone_with_another_text_is_taken` |

### B2. Typed, not yet in the file

| Id | Event | Right outcome | Level | Today |
|---|---|---|---|---|
| F07 | Another's text, reported | asks | F | **real**: `a_change_on_disk_under_pending_edits_asks_and_keep_mine_writes` |
| F08 | Another's text, not reported; autosave or ⌘S | asks, the other's text stays | F | **real**: `a_write_never_replaces_a_version_nobody_reported` |
| F09 | The same; the tab closes, the connection closes, or Jnana quits | closing the tab asks; else a draft is kept and comes back with the bar | F | **real**: `a_change_nobody_reported_keeps_the_text_through_closing`, `a_change_nobody_reported_keeps_the_text_through_quit` |
| F10 | An earlier text of the tab's own is put back, not reported; ⌘S | asks | F | **real**: `saving_over_an_earlier_text_put_back_asks` |
| F11 | Another program writes the very text the tab holds | Saved, no bar | F | **real**, not yet run: `f11_another_program_writing_the_tabs_own_text_leaves_it_saved` |
| F12 | The file is gone; you type on | your typing writes it again, and only then Saved | F | **real**, not yet run: `f12_typing_on_over_a_gone_file_writes_it_again` |
| F13 | The file is gone; ⌘S | written again at its place, Saved | F | **real**: as F04 |
| F14 | The file is gone; quit | a draft is kept, the file is not brought back | F | **real**: as F04 |
| F15 | The write fails: no rights, disk full, folder gone | "Couldn't save" with the reason; text kept, never Saved, also after a second failure; closing asks | F | **real**: `two_failed_writes_never_read_as_saved`, `closing_a_tab_whose_save_fails_asks_and_loses_nothing` |
| F16 | Jnana crashes while you type without a pause | the text comes back, but for the last moments | F | **real**, not yet run: written at the latest 3 s after the first key not yet written: `f16_unbroken_typing_reaches_the_file`, `f16_unbroken_typing_reaches_the_draft`, `f16_the_longest_wait_lets_a_composition_end_but_not_for_ever` |
| F57 | You type for over 3 s, so the file gets that text, then undo it all without a pause | unsaved at once; ⌘S, closing and quitting write the file; a second tab hears at the pause, not at each write | F | **real**, not yet run: `f57_text_undone_while_typing_is_unsaved_and_saved_by_cmd_s`, `f57_text_undone_while_typing_is_written_by_closing_and_quitting`, `f57_a_second_tab_takes_the_text_at_the_pause` |

### B3. Typed and saved

| Id | Event | Right outcome | Level | Today |
|---|---|---|---|---|
| F17 | `git restore` brings an earlier text of this tab, at once or after the file was gone | taken quietly; one Undo gives the typed text back, saved as your edit (#279) | W | **real**, not yet run: `f17_a_restore_of_an_earlier_text_is_taken_and_undo_has_the_typed_one` |
| F18 | `git restore` or a branch brings a text this tab never held | as F17 (#279) | W | **real**, not yet run: `f18_a_text_never_held_is_taken_and_undo_has_the_typed_one` |
| F19 | Stash, then pop | the tab switches quietly at each, no bar (#279) | W | **real**, not yet run: `f19_stash_and_pop_switch_the_tab_without_asking` |
| F20 | Late or repeated reports of the tab's own writes | no bar | F | **real**: `twenty_quick_saves_of_the_tab_never_ask`, `a_file_tab_edited_and_run_at_once_never_reports_its_own_writes` |
| F21 | You type and press ⌘S as an automatic write has just landed | no bar, newest text saved | F | **real**: `saving_while_a_landed_write_is_not_yet_recorded_does_not_ask` |
| F54 | You type a letter, or a dead accent or input method is still composing, in the moment the tab is about to switch | your text stays and the tab asks; a composition is waited for | F | **real**, not yet run: `f54_a_letter_typed_in_the_moment_of_the_switch_is_kept_and_asks`, `f54_a_switch_waits_for_a_composition_to_end` |
| F56 | Two switches in a row | two Undos bring your text back | W | **real**, not yet run: `f56_two_switches_in_a_row_take_two_undos` |

### B4. The bar is up

| Id | Event | Right outcome | Level | Today |
|---|---|---|---|---|
| F22 | Reload | takes what the file holds at the press; Undo brings yours back | F | **real**: `reload_takes_what_the_file_holds_when_pressed`, `undo_brings_the_text_back_after_reload` |
| F23 | Reload, and the file is gone or can't be read | nothing is taken, the bar says why | F | **real**: as F22 |
| F24 | Keep mine, or ⌘S and Replace | your text is written and the bar goes | F | **real**: `saving_over_a_changed_file_asks_first` |
| F25 | The same, and the file changed once more | nothing is written, asks again | F | **real**: as F24 |
| F26 | Another program writes yet another text | the bar is about the newest | F | **real**, not yet run: `f26_the_bar_is_about_the_newest_text` |
| F27 | The file goes back to what this tab last saved, with newer typing in the tab | never a stale version: the bar offers what is there, or goes and the typing is saved | F | **real**, not yet run: `f27_the_file_back_at_the_last_save_is_never_offered_stale` |
| F28 | You type on; Jnana crashes | the text is in a draft | F | **real**: `held_text_is_drafted_while_typing` |
| F29 | Close, quit | the tab asks; quitting keeps a draft that comes back with the bar | F | **real**: `a_file_changed_on_disk_is_asked_about_and_keeps_its_text`, `quitting_keeps_the_text_of_a_file_changed_on_disk` |

### B5. Letters that couldn't be read

| Id | Event | Right outcome | Level | Today |
|---|---|---|---|---|
| F30 | Autosave, ⌘S, close or quit on a file that isn't UTF-8 | its bytes never change; the typed text is kept and said to be unsaved | F | **real**: `a_file_that_isnt_utf8_keeps_its_bytes`, `a_file_that_isnt_utf8_is_never_written` |
| F31 | A statement holding such letters is run | not sent, and said | F | **real**: `a_statement_with_unread_letters_is_never_sent`, `unread_letters_stay_unsent_until_reload_or_keep_mine` |
| F32 | The file becomes UTF-8, nothing typed | taken quietly, statements run again; Undo brings the unread letters back, and they are asked about before any write | F | **real**, not yet run: `f32_a_badly_read_file_made_utf8_is_taken_and_undo_asks` |
| F33 | The file becomes UTF-8 under typed text | asks | F | **real**: as F31 |
| F34 | Undo after Reload brings the unread letters back | asks before writing them | F | **real**: `a_badly_read_text_undone_back_is_asked_about` |
| F35 | A byte order mark | stays in the file, never in the text | F | **real**: `a_byte_order_mark_stays_in_the_file_and_out_of_the_text`; through a quiet reload and its Undo, not yet run: `f35_a_byte_order_mark_stays_through_a_quiet_reload_and_its_undo` |
| F36 | Save as over another file that isn't UTF-8, which you chose to replace | replaced | F | **FAILS** #243: refused |

### B6. While a write is under way, and places

| Id | Event | Right outcome | Level | Today |
|---|---|---|---|---|
| F37 | You rename the file, or its folder, in Jnana during a write | the newest text at the new place; the old one doesn't come back | F | **real** for a file: `a_write_racing_a_rename_ends_up_at_the_new_path`, `an_older_write_never_replaces_newer_text_after_a_rename` |
| F59 | The same, and the text written to the old name can't be moved to the new one | "Couldn't save", never Saved; ⌘S or Retry writes it at the new name | F | **real**, not yet run: `f59_a_write_that_cannot_follow_a_rename_has_failed` |
| F38 | You move it to the trash in Jnana during a write | it doesn't come back; the text stays in the tab | F | **real**, not yet run: `f38_a_write_under_way_never_brings_a_removed_file_back`; afterwards `a_tab_follows_its_file_when_renamed_and_keeps_its_text_when_trashed` |
| F39 | ⌘S or close during a write | the newest text lands last | F | **real**: `a_save_by_hand_during_a_write_lands_last`, `closing_mid_write_keeps_the_newest_and_twins_do_not_overwrite` |
| F40 | A write takes longer than 5 s | no false bar, and Saved only when it landed | F | **none**: the test's clock runs every waiting task, so no write can be held while 5 s pass |
| F41 | ⌘S or close while a slow folder is written | the window stays alive | F | **FAILS** #252 |
| F42 | One folder hangs | files elsewhere are saved as always | F | **part**, not yet run: `f42_a_write_that_hangs_holds_up_no_file_elsewhere` shows that no lock is shared; the test runs writes on one thread, so a hung write itself isn't shown |
| F43 | The file's folder is made only by its first save | watched from then on | W | **real**: `a_folder_made_later_is_watched` |
| F44 | The folder is renamed outside Jnana, and later comes back | gone, as F04, then watched again | W | **FAILS** #235: not watched again |

### B7. One file in two tabs

| Id | Event | Right outcome | Level | Today |
|---|---|---|---|---|
| F45 | One tab saves, the other has nothing typed | the other takes it, also a text it once held, also when opened through a link | F | **real**: `one_file_in_two_tabs_never_loses_either_text`, `a_text_held_once_and_written_back_by_another_tab_is_taken`, `two_spellings_of_a_file_are_one` |
| F46 | Both have typed | the first saved has the file; the other keeps its text and asks | F | **real**: `one_file_in_two_tabs_never_loses_either_text` |
| F52 | Another program writes the file, also back to a text a tab here wrote | both tabs see it: the saved one takes it, one with unsaved text asks; neither writes it back | W | **real**, not yet run: `f52_another_programs_write_reaches_both_tabs_of_a_file`, `f52_a_tab_with_unsaved_text_asks_while_its_twin_takes_the_write` |
| F58 | Ten seconds of typing in one tab, a pause, then the other tab | one Undo there brings back the text from before all of it | F | **real**, not yet run: `f58_one_undo_in_the_second_tab_takes_all_of_the_typing_back` |

### B8. An agent at the file

| Id | Event | Right outcome | Level | Today |
|---|---|---|---|---|
| F47 | The bar is up: it edits, saves, runs, renames, moves or deletes | refused with the reason; file and text stay; reading works | F | **real**: `an_agent_leaves_a_file_changed_on_disk_to_the_user` |
| F48 | It edits, and the save after it finds another's text | told that its edit isn't on disk yet | F | **FAILS** #235: told that it worked |
| F49 | The file is gone: it edits | the file doesn't come back unless you save it, and the agent is told | F | **real**, not yet run (#280): `f49_an_agent_does_not_edit_a_deleted_file` |
| F50 | Its delete card waits while you type, or while the file changes | your text stays; the card says that the file changed | F | **real**: `a_delete_card_does_not_take_text_typed_while_it_waited`, `a_delete_card_says_the_file_changed_on_disk` |
| F51 | The file isn't UTF-8: it edits or saves | refused, the bytes stay | F | **real**: `an_agent_never_writes_a_file_that_isnt_utf8` |
| F53 | The file is gone: a run, the user's or an agent's, would write the queries' names into the text | no name is written and the file stays gone; the run itself goes on | F | **real**, not yet run: `f53_a_run_writes_no_name_into_a_deleted_file` |
| F55 | An agent's edit, and the text changes (a switch, or your typing) while it shows its lines | nothing is edited, and the agent is told to read the file again | F | **real**, not yet run: `f55_an_agents_edit_in_the_moment_of_a_change_edits_nothing` |

---

## Questions only the user can answer

1. **?1 (T08)** Answered: no note.
2. **?2 (T41)** Answered: any agent may end what another agent left open. The line runs between the user and agents.
3. **?3 (F18)** Answered (#279): the tab takes the new text quietly and keeps yours in Undo; only text not yet saved asks.
4. **?4 (T70)** Answered: agents write in your open transaction on MySQL too, and the write card says in one line that a deadlock can undo your changes.
5. **?5 (T72)** Answered: "Always allow" is enough for a procedure or block that may hide an end, as for a COMMIT. An explicit ROLLBACK always asks.
6. **?6 (T77)** Decided with the design: `START TRANSACTION` is not sent, and the agent goes on in the open transaction.
