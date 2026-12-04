# Phase 6: live terminal test on the local databases

This is a hands-on run of the terminal tab (docs/PHASE6.md, decisions 1–14) in the running debug app. It covers all three local Docker databases and is watched by the project owner. Each case is marked pass, fail (with an issue) or blocked.

## Connections (created in the app for this run)

| Name | Engine | Host / port | Database | User | Environment |
|---|---|---|---|---|---|
| Local Postgres | PostgreSQL 16 (`jnana-postgres`) | localhost:5432 | shop | postgres | Development |
| Local MariaDB | MariaDB 11.4 (`jnana-mariadb`) | localhost:3306 | shop | jnana | Development |
| Local Oracle | Oracle Free 23 (`oracle`) | localhost:1521 | FREEPDB1 | jnana | Development |

The NFS / podimpl connection is not used. Writes go only to a scratch table, `jnana_tt`, which is created and dropped during the run. The seed tables are only read.

## Common cases (run on every engine)

| # | Case | Expect |
|---|---|---|
| C1 | ⌃` opens a terminal on the front connection; open a second one | Tab in the connection's strip, welcome lines, native prompt; pool strip lists "Terminal" with its server id, outside the pool limit |
| C2 | Single-line SELECT with terminator | Aligned text output, row count, block time at right, ok gutter mark |
| C3 | Multi-line statement; Enter without terminator | Enter adds a line (continuation prompt); runs on the terminator |
| C4 | Syntax error | Error block, error gutter mark, position points into the typed text |
| C5 | Wide result (many columns) | No soft-wrap; block scrolls sideways (⇧-scroll) |
| C6 | Long result (several hundred rows) | Paged inside its block |
| C7 | NULL vs empty string | NULL shows as muted `(null)`, empty string blank |
| C8 | Long-running statement, Esc / ⌃C | Cancelled, cancelled gutter mark, prompt returns |
| C9 | ↑ / ↓ input history, ⌃R search | Recalls the tab's inputs; ⌃R searches history |
| C10 | Completion | Tables and columns from the catalog complete |
| C11 | ⌘↑ / ⌘↓ between blocks; ⌘C on a block | Moves block focus; copy offers statement, result, both |
| C12 | "Open in grid" on a result | Opens a query tab with the statement |
| C13 | Write in a transaction (`jnana_tt`) | Commit gate inline under the block; Commit and Roll back work; closing the tab with an open txn asks first |
| C14 | DDL (`CREATE` / `DROP jnana_tt`) | Runs; explorer catalog refreshes |
| C15 | Settings button and sheet | Shows the engine's groups; changing one equals typing it; "N changed" count; typed SETs update the sheet live |
| C16 | Reset to defaults | Resets settings and formats; keeps variables unless ticked |
| C17 | Settings are per terminal | A SET in terminal 1 does not change terminal 2 |
| C18 | Refused commands (programs, CONNECT, STARTUP…) | Refused with a reason and an alternative; nothing sent to the server |
| C19 | Unknown client command | "`<command>` isn't supported in Jnana's terminal yet"; never sent as SQL |
| C20 | Files: write output, write statement, execute a file, relative path | File written and linked in the block; executed file's statements run |
| C21 | `\e` / `EDIT` | Opens the statement in the connection's scratch tab |
| C22 | Show result history from a block's menu | Opens "Results · <first words>" for that statement |
| C23 | ⌘Y Recent queries | Terminal runs appear with source Terminal |
| C24 | Restart the app | Blocks and settings restored; connection reconnects when the tab is focused |
| C25 | Close the tab | Its connection closes; pool strip entry gone |

## PostgreSQL (psql)

| # | Case | Expect |
|---|---|---|
| P1 | `\d`, `\dt`, `\dv`, `\df`, `\dn`, `\du`, `\l`, `\d customers` | Native psql-style listings |
| P2 | `\x`, `\x auto`, `\gx` | Expanded output; `\gx` once only |
| P3 | `\timing`, `\pset border 2`, `\pset null '∅'`, `\pset format csv` | Output changes; settings sheet updates |
| P4 | `\set id 5`, `select * from customers where id = :id;`, `\echo :id` | Substitution; "Ran as" shown |
| P5 | `\g`, `\watch 2` (then cancel) | Re-runs; watch repeats until Esc |
| P6 | `\o /tmp/…/out.txt` … `\o`, `\w file`, `\i`, `\ir` | Files written / executed; links in the block |
| P7 | `\copy (select …) to 'file' csv`, `\copy jnana_tt from 'file' csv` | Rows written / loaded |
| P8 | `\!`, `\o |cat`, `\copy … program` | Refused |
| P9 | `\?`, `\h select` | Help text |
| P10 | Prompt state | `shop=>`, `shop=*>` in a txn, `shop=!>` after an error in a txn |

## MariaDB (mysql)

| # | Case | Expect |
|---|---|---|
| M1 | `select … \G` | Vertical output |
| M2 | `use shop`, `status`, `help`, `warnings`, `show warnings` | Native output; prompt `MariaDB [shop]>` |
| M3 | `delimiter //`, a statement ending in `//`, `delimiter ;` | Custom delimiter honoured |
| M4 | `source file`, `\. file`, `tee file` … `notee` | File executed / written |
| M5 | `LOAD DATA LOCAL INFILE` into `jnana_tt` | Rows loaded |
| M6 | `system ls`, `pager less` | Refused |
| M7 | Settings: vertical output, auto-vertical, binary-as-hex | Comment block written, output changes |
| M8 | Binary / blob column | Shown as hex |

## Oracle (SQL*Plus)

| # | Case | Expect |
|---|---|---|
| O1 | `select * from customers fetch first 5 rows only;` and `… limit 5 offset 2;` | Runs; LIMIT shown as "Ran as" FETCH FIRST / OFFSET |
| O2 | PL/SQL block ending in `/`; `EXEC` | Runs on `/` |
| O3 | `SET SERVEROUTPUT ON` + `dbms_output.put_line` | Server output shown in the block |
| O4 | `DESCRIBE customers` | SQL*Plus-style description |
| O5 | `SET LINESIZE`, `PAGESIZE`, `FEEDBACK OFF`, `NULL '-'`, `TIMING ON`, `COLUMN email FORMAT a20` | Output changes; sheet updates |
| O6 | `DEFINE id = 5`, `&id`, `&&id`, `VARIABLE n NUMBER`, `PRINT n` | Substitution; bind variable printed |
| O7 | `SHOW USER`, `SHOW ERRORS` after a bad procedure | Native output |
| O8 | `WHENEVER SQLERROR EXIT` then an error | Behaviour as decided (no exit of the app) |
| O9 | Dates | NLS formats `YYYY-MM-DD HH24:MI:SS` / `.FF3` |
| O10 | `SPOOL file` … `SPOOL OFF`, `SAVE file`, `GET file` + `/`, `@file`, `@@file`, `START file` | Files written / read / executed |
| O11 | `HOST ls`, `CONNECT`, `STARTUP`, `SHUTDOWN` | Refused with a reason |
| O12 | `PROMPT hello` | Echoed |

## Results (5 Dec 2026, debug build 7cab08e, driven through the automation driver in docs/AUTOMATION.md)

The connections were created as environment Local, not Development. The project owner watched the window.

**Pass, Postgres:**
- C1 (two terminals, pids 1862 and 1875), C2, C4, C6 (300 rows paged, 103 hidden), C7, C9 (↑ history), C13, C14, C17.
- C3: Enter on an incomplete input adds a line, and the terminator runs it.
- C8: ⌃C cancelled, with the server's "canceling statement due to user request".
- P1–P7, P8, P9, P10 (`shop=>`, `shop=*>`, `shop=!>`), and `\watch` with ⌃C.
- C5: wide results ran. The visual check of the full-width fix (75f93df) is the owner's.

**Pass, MariaDB:**
- M1–M6, M8 (`0x0102FF`).
- `LOAD DATA LOCAL INFILE` with `\N` → NULL.
- `nosuchcmd` with no terminator continues, as the mysql client does.

**Pass, Oracle:**
- O1: LIMIT ran as `OFFSET 2 ROWS FETCH NEXT 3 ROWS ONLY`, with "Ran as".
- O2–O4, O5, O6 (DEFINE/&, VARIABLE/PRINT), O7, O10, O11, O12.
- `SET SQLPROMPT` is unsupported, with the right message.
- DATE values use the NLS format.

**Fail (sent to db-owner):**

| # | Engine | Finding |
|---|---|---|
| F1 | MariaDB | Stale warnings: an earlier error or warning repeats under later table-less SELECTs, `source` statements and the tee file |
| F2 | MariaDB | Several result sets from one statement (`delimiter //`, `select 1 as a; select 2 as b //`) are merged into one table |
| F3 | Oracle | TIMESTAMP shows 6 fractional digits although NLS_TIMESTAMP_FORMAT is `.FF3`. TIMESTAMP WITH TIME ZONE shows no zone |
| F4 | Postgres, Oracle | Substitution (`:var`, `&var`) shows no "Ran as" (decision 14) |
| F5 | Oracle | The transaction summary shows the generated bind wrapper for `exec :n := …`, not the typed text |
| F6 | Oracle | A procedure with compile errors says "Procedure created." instead of "Warning: Procedure created with compilation errors." |
| F7 | Postgres | psql describe commands (`\d`, `\l`) show `(null)`; psql leaves those cells empty |
| F8 | Postgres | `\o file` also writes the prompt and statement; psql writes only query output |
| F9 | All | Many trivial statements take ~100 ms elapsed, others 0–7 ms. The source of this delay still has to be found |

**Needs a real-keyboard check (the driver's synthetic keys may differ):**
- K1: Esc while a statement runs came back unhandled; ⌃C works.
- K2: **Confirmed by the owner on a real keyboard:** Tab doesn't take a completion (Enter does), and with no menu open it inserts two spaces. Sent to terminal-owner.
- F1 fix: the owner approved vendoring sqlx-mysql 0.9.1 with a patch that exposes the warning count (option 1, over an extra query per statement).

**Open questions for the project owner:**
- Q1: a PL/SQL block or EXEC that only reads (e.g. `dbms_output.put_line`) counts as a write and opens the commit gate. That's the classifier's "unclassifiable = write" rule.
- Q2: after `WHENEVER SQLERROR EXIT`, an error printed "Commit complete." and the terminal carried on. SQL*Plus would commit and disconnect.

**Re-test (5 Dec, build 4892740):**
- **Pass:**
  - F1: no stale warnings; a real warning shows once.
  - F2: two result sets, a group stops at its first error, and CALL shows both sets and then "Query OK".
  - F3: `.368` and `19:08:59.488 +00:00`.
  - F4: "Ran as:" shown muted, for psql and SQL*Plus.
  - F5: the transaction shows `exec :n := 41 + 1`.
  - F6: "Warning: Procedure created with compilation errors."
  - F7: `\d` cells are blank.
  - F8: the `\o` file holds only the output.
  - Q2 / decision 15: an inserted row was rolled back, with "Stopped: WHENEVER SQLERROR EXIT. Rolled back; nothing was committed."
  - K1: Esc cancels a run. Not reproduced on this build; `press` showed Interrupt in `Terminal > Input` handled it.
  - K2: Tab completes (3628e07). It still needs the owner's check by hand.
- **Open:** F9. The db logged 2.8 ms for `select 1 as one` while the block showed 107 ms, so the delay is in the terminal's path. Sent to terminal-owner.

**Re-test (5 Dec, build ccd6be8):**
- **F9, pass:** blocks show the statements' server time: `select 1 as one;` 3 ms, `select now();` 2 ms, a 3-row SELECT 1 ms. Measured from the driver, with Jnana in the background, the round trip was 620–700 ms; nearly all of it is the driver's 400 ms on-screen pause and process start-up, and there were no spikes.
- **F9, still open underneath:** `\dt` (a describe, which keeps the wall clock) took 96 ms with Jnana in the background, despite the App Nap guard. The UI-thread wake-up delay is still there; SQL blocks just no longer show it.
- **F10 (new, Postgres):** `RAISE NOTICE` / `RAISE WARNING` in a DO block show only "DO". psql prints `NOTICE:  …` and `WARNING:  …` before it.
- **Theme:** the ⌘K "Switch to light theme" command works through the driver (preference now `light`). The terminal's colours all come from theme tokens, with no hard-coded values. Its look in each theme is for the owner to judge on screen (the driver has no screenshots yet).

**Re-test (5 Dec, build 9fa03a0: variant D chunk 1, notices, prompt commands):**
- **Pass:**
  - F10: the DO block prints `NOTICE:  hello from a notice`, `WARNING:  and a warning`, then `DO`.
  - The pills: `[pg 16][postgres@shop] ❯`. `/pg_catalog` shows while search_path is changed, and Oracle shows `SYSTEM` after `ALTER SESSION SET CURRENT_SCHEMA`.
  - The Oracle `[txn 1]` pill after an insert. Each block records the context it was typed in (`at`).
  - `\set PROMPT1`, mysql `prompt` and `SET SQLPROMPT` are refused with "Jnana's terminal uses its own prompt."
- **Fail:**
  - F11 (MariaDB): the user pill reads `jnana@%@shop` (host part kept). Sent to terminal-owner.
  - F12 (Oracle): the dialect reads `ora 23.0.0.0.0`, not `ora 23ai`. Sent to terminal-owner.
  - F13 (MariaDB, safety): a typed `SET autocommit = 0` isn't tracked, so a following write opens a server transaction with no commit gate and no `txn` pill. Sent to db-owner.

**Re-test (5 Dec, build 6f62d8e: variant D chunks 2–3, autocommit):**
- **Pass:**
  - F11: MariaDB reads `jnana@shop`.
  - F12: Oracle reads `ora 23ai`, and the version shows while idle (collapse 0 at 178 columns).
  - F13: after a typed `SET autocommit = 0`, an insert opens a tracked transaction. `SET autocommit = 1` then says "Turning autocommit on committed the open transaction."
  - The MariaDB 1064 error gets the statement line and a caret.
  - psql `\set AUTOCOMMIT off` is refused, since it was never emulated.
  - Colour results is on by default.
- **Fail:**
  - F14 (all engines): the error mark in the gutter is blank. `IconName::X` points at `icons/x.svg`, which GPUI Kit's assets don't include. Sent to terminal-owner.
- **For the owner's eyes:** the type colours, the header hairline, and the message labels.
- **Wider run, same build:**
  - **Pass, Postgres:** types (numeric, timestamptz, uuid, json), `\x` records, NOTICE/WARNING/DETAIL/HINT, a transaction aborting with a caret, `\d orders`, a 200k-row aggregate.
  - **Pass, MariaDB:** JSON, uuid and decimal values, `\G`, `show warnings`, the caret on `wher`, START TRANSACTION … ROLLBACK, `desc`.
  - **Pass, Oracle:** JSON, a timestamp with zone, DBMS_OUTPUT above "PL/SQL procedure successfully completed.", ORA-00904 / ORA-01476, an insert and rollback, `show user`.
  - **Fail:**
    - F15 (MariaDB, minor): the footer lacks the warning count (`1 row in set, 1 warning (…)`). Sent to db-owner.
    - F16 (Oracle): `desc` of a missing object shows ORA-04043 as ordinary output with an ok mark. Sent to db-owner.

**Re-test (5 Dec, build da190dd):**
- F14: the error × and the transaction pill's icon draw; the log has no missing-asset errors.
- F15: `1 row in set, 1 warning (0.004 sec)`.
- F16: `desc orders` (Oracle, ORA-04043), `\d nosuch` (Postgres) and `desc nosuch` (MariaDB, ERROR 1146) each fail the block with the client's own wording.
- Colour results now starts from Preferences › Terminal (51c939d; on by default).

**Full run (5 Dec, build da190dd, driven in the app through the MCP bridge `jnana --mcp`):**
- **Pass, Postgres:** P1–P10; C2–C9, C13, C14, C18–C20; Esc cancels a running `\watch`; ↑ recalls history.
- **Pass, MariaDB:** M1–M8 (M7 by driver only), `delimiter`, `source` / `\.`, `tee` (the file keeps the native `MariaDB [shop]>` prompt), LOAD DATA LOCAL, the refusals, hex output, the `txn` pill and commit gate, the 1064 caret, NULL.
- **Pass, Oracle:** O1–O12; `WHENEVER SQLERROR EXIT ROLLBACK` rolls the insert back (count 0); SPOOL keeps `SQL>`.
- **Driver gap, not a product defect:** the bridge lists 8 tools. It has no `focus_terminal`, `terminal_settings`, `dispatch_action` or `wait_idle`, though AUTOMATION.md lists them. Keys go to whatever has focus, so a run must start with `connect` or `new_terminal`. Without that, the first keys of this run went to a hidden terminal. Sent to terminal-owner.
- **Open, minor:** meta commands that wait on the clock (`\dt`, describe, `show user`, save/get) still take about 100–170 ms longer than their query before the UI wakes.

**QA run (5 Dec, through 30cc927):**
- **Workspace tests:** two failures, fixed. `preferences_rows_and_set` gained the Colour results row (12d44a8). `palette_focus` raced on a shared history.db across parallel tests (dfb19ab); the product side of that race is with db-owner.
- **Live DB tests:** `live` 24/24. `live_console` (Oracle) assumed a committing LOAD; LOAD stays uncommitted (decision 15), and the test now commits (12d44a8).
- **Found by the rerun:** Oracle TIMESTAMP WITH TIME ZONE showed UTC wall time with the zone's offset (18:31 +05:30 read 13:01 +05:30), in the grid too. Fixed in oracle-rs patch 28 (b973e49).
- **Owner's report:** ⌘⇧[ / ⌘⇧] skipped terminal tabs (bea8ce4). Verified via MCP on 30cc927, Oracle with three query tabs and a terminal:
  - ⌘⇧] steps Test file.sql → Terminal → (wrap) scratch, and ⌘⇧[ steps back the same way.
  - ⌃- / ⌃⇧- return to the terminal.
  - ⌘] / ⌘[ switch connections from a terminal and back to it.
- **Driver tools:** focus_terminal, terminal_settings, dispatch_action and wait_idle exist now (b3eefde, b740e3c).
- **Visual regression:** not run; it needs Xvfb and ImageMagick (Linux), which this Mac doesn't have.

**Not covered by the driver** (manual): C10 completion menu, C11 ⌘↑/⌘C, C12 Open in grid, C15/C16 settings sheet and Reset, C21 `\e`, C22 Show result history, C23 ⌘Y, C24 restart, C25 close with an open transaction, and M7 (the vertical output settings).
