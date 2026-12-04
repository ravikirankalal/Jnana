# Phase 6: SQL terminal tab

Phase 6 adds a fourth kind of tab, alongside query/file tabs, table tabs and the scratch tab: the terminal tab. It is a SQL console that behaves like the official client for its engine (psql, the mysql/mariadb client, SQL*Plus/SQLcl). It has the comforts of a modern shell setup: oh-my-zsh prompts in iTerm, plus pgcli/mycli-style completion.

## Direction (project owner, 4 Dec 2026)

- **SQL only.**
  - It never opens a system shell.
  - Shell escapes are refused, each with a clear message:
    - psql `\!`;
    - mysql `system` and `\!`;
    - SQL*Plus `HOST`, `!` and `$`.
  - The same goes for anything else that reaches the operating system.
- **Engine-aware.**
  - Each engine gets its own client's console behaviour: meta-commands, the statement terminator, the output format and the prompt.
  - Examples:
    - psql: `\d`, `\dt`, `\x`, `\timing`.
    - mysql: `\G`, `use`.
    - SQL*Plus: `DESCRIBE`, `/` to run the buffer, `SET SERVEROUTPUT ON`.
- **Transaction-aware.**
  - The prompt shows the transaction state, the way psql's `=*>` does.
  - Pending writes, commit and rollback all show in the prompt.
  - The Production gate still applies.
- **Completion and history.**
  - It completes from the catalog and from keywords, as you type.
  - It searches recent queries (Ctrl+R style) and shares history with the rest of the app.
- **SQL files.**
  - It runs `.sql` files the way each official client does: psql `\i`/`\ir`, mysql `source`/`\.`, SQL*Plus `@`/`@@`.
  - Completion covers file paths.
- **Dedicated connection.**
  - Each terminal tab has its own connection, outside the shared query pool.
- **Easy copying.**
  - One action copies a statement, a result, or both. A result can be copied as text, TSV, CSV or Markdown.
- **Connection information on the tab:** status, engine, server, database or schema, user, transaction state, and Production marking.

## References

The canvas records which idea comes from which app.

| Source | What to borrow |
|---|---|
| psql | Prompt with transaction marker (`=#`, `=*#`, `=!#`), meta-commands, `\x` expanded display, `\timing` |
| mysql/mariadb client | `\G` vertical output, `source`, `use`, `warnings` |
| SQL*Plus / SQLcl | Buffer and `/`, `@`/`@@` scripts, `DESCRIBE`, `SET` options, DBMS_OUTPUT; SQLcl's history and completion |
| pgcli / mycli / litecli | Completion as you type, syntax highlighting, bottom toolbar, multi-line editing |
| oh-my-zsh + powerlevel10k | Segmented prompt with status, right prompt with timing, transient prompt |
| iTerm2 | Marks per command, jump between commands, copy mode |
| Warp | Each command and its output as one block you can select and copy |

## Decisions (project owner, 4 Dec 2026; canvas approved: https://claude.ai/artifact/L7Nf4taz5kkwGMeS5z1iPc)

1. **Where it lives.** A terminal tab sits in its connection's tab strip, like a query tab. A connection can have several. Proposed shortcut: ⌃` to open a terminal on the front connection.
2. **The dedicated connection.**
   - It's held for the tab's whole life and isn't counted in the pool limit.
   - It's shown in the pool strip as "Terminal" with its pid.
   - It's closed when the tab closes; closing with an open transaction asks first.
3. **Output.**
   - Results render as text, the way the engine's client prints them: aligned columns, row count, timing.
   - Results aren't put in a grid. One action, "Open in grid", opens a result in a query tab.
   - Long results are paged inside their block.
4. **Blocks.**
   - Each statement and its output form one block, with a gutter mark (ok, error, cancelled).
   - ⌘↑ and ⌘↓ move between blocks.
   - ⌘C on a selected block offers statement, result, or both.
5. **Running statements.**
   - Enter runs once the statement is complete: terminator, `\g`, or `/` on Oracle. Otherwise Enter adds a new line.
   - Esc or ⌃C cancels a running statement.
6. **The scratch file.** Terminals never change it on their own; only `\e` and `EDIT` open a statement there for editing.

7. **Placement.** Terminal tabs live in the connection's tab strip, not a bottom panel.
8. **Restarts.** A terminal's blocks persist across restarts, and its connection reconnects when the tab is focused. A held Production connection waits for Connect.
9. **Console commands.**
   - Jnana implements each client's commands itself. It never runs psql, mysql or SQL*Plus.
   - **First release:**
     - **Postgres:**
       - describing: `\d`, `\dt`, `\dv`, `\df`, `\dn`, `\du`, `\l`;
       - display: `\x`, `\timing`, `\pset`;
       - running: `\g`, `\gx`, `\watch`;
       - files: `\i`, `\ir`;
       - variables: `\set`, `\echo`;
       - help: `\?`, `\h`.
     - **MariaDB:** `\G`, `use`, `source`, `warnings`, `status`, `help`, `delimiter`.
     - **Oracle:**
       - `/`, `@`, `@@`, `DESCRIBE`, `EXEC`, `PROMPT`;
       - `SET SERVEROUTPUT`, `LINESIZE`, `PAGESIZE`, `TIMING`, `FEEDBACK`, `NULL`;
       - `SHOW USER`, `SHOW ERRORS`, `COLUMN … FORMAT`;
       - `DEFINE` and `&` substitution, `VARIABLE`/`PRINT`;
       - `WHENEVER SQLERROR`.
   - **Editing:** `\e` and `EDIT` open the statement in the connection's scratch tab.
   - **Refused by name, with a reason:**
     - `STARTUP`, `SHUTDOWN`, `RECOVER`, `ARCHIVE LOG`, `COPY`;
     - `CONNECT`, because the terminal's connection is fixed. The message suggests opening a terminal on the other connection.
   - **Unsupported:** any other client command says "`<command>` isn't supported in Jnana's terminal yet". It is never sent to the server as SQL.
10. **Files: allowed. Programs: refused.**
    - **Allowed, like the official clients:**
      - `\o file`, `\copy … to file`, `SPOOL file` and `tee`, at any path the user types. The block links the written file.
      - `\copy … from file` loads data, through the Production gate like any write.
    - **Refused:**
      - anything that runs a program: `\!`, `HOST`, `system`;
      - output piped to a command: `\o |cmd`, `\g |cmd`;
      - `\copy … program`;
      - mysql `pager`.
    - **Server-side commands** (`COPY … TO PROGRAM`, `INTO OUTFILE`) are SQL. They go through as SQL, with a warning on Production.
11. **Files: execute, read and write with each client's standard commands.**

    | | Postgres (psql) | MariaDB (mysql) | Oracle (SQL*Plus / SQLcl) |
    |---|---|---|---|
    | Execute a file | `\i`, `\ir` | `source`, `\.` | `@`, `@@`, `START` |
    | Read statements into the prompt | `\e file` (loads into the prompt; no outside editor) | — | `GET file` (then `/`) |
    | Read data into a table | `\copy t FROM 'file'` | `LOAD DATA LOCAL INFILE` | `LOAD t file.csv` (SQLcl) |
    | Write output | `\o file` … `\o` | `tee file` … `notee` | `SPOOL file` … `SPOOL OFF` |
    | Write the statement | `\w file` | — | `SAVE file` |
    | Write results as data | `\copy (query) TO 'file' CSV` | (`INTO OUTFILE` is server-side) | `SET SQLFORMAT csv` + `SPOOL` (SQLcl) |

    - File paths complete as you type.
    - Relative paths resolve from the folder of the file being run.
    - Each block links the files it read or wrote.
    - Loading data goes through the Production gate.

12. **Terminal settings (project owner, 4 Dec, after testing).**
    - Every console behaviour setting a client sets with its own commands shows up in a settings view for that terminal. Examples: psql `\x`, `\timing`, `\pset …`, `\set`; mysql `\G`-style vertical output, `delimiter`, `warnings`; SQL*Plus `SET LINESIZE`, `PAGESIZE`, `SERVEROUTPUT`, `TIMING`, `FEEDBACK`, `NULL`, `COLUMN … FORMAT`, `DEFINE`.
    - The settings are bound to that terminal only: a SET in one terminal never changes another. They persist with the terminal across restarts. Changing one in the view is the same as typing the command.
    - Defaults for a clean render in a terminal are set per engine in Preferences, and every new terminal starts from them. Mockups come first.
13. **Owner's test findings (4 Dec):**
    - LIMIT works on Oracle: a top-level `LIMIT` is rewritten to `FETCH FIRST`/`OFFSET`, shown as "Ran as". Since 4 Dec this covers query tabs too, not just the terminal (Oracle 12c+). History keeps the statement as typed.
    - Results never soft-wrap; wide output scrolls horizontally.
    - The tab is one flowing transcript, with the live prompt inline after the last output.
    - The native prompt and the typed text share one line, and the oh-my-zsh segments become a right prompt.
14. **Terminal settings canvas approved (project owner, 4 Dec): https://claude.ai/artifact/Dcjn6nPmQErXrEgV82Q7vx**, with sources in `docs/prototype/phase6/`.
    - **Default timing is off on every engine.** Each block already shows its time at the right.
    - **NULL shows as a muted `(null)` on every engine**, so it can't be confused with an empty string.
    - **Oracle Session group.** `NLS_DATE_FORMAT 'YYYY-MM-DD HH24:MI:SS'` and `NLS_TIMESTAMP_FORMAT 'YYYY-MM-DD HH24:MI:SS.FF3'` are sent when the connection opens and again on reconnect. They show in the terminal's settings and in Preferences.
    - **Other Oracle defaults:** LINESIZE 32767, PAGESIZE 50000, SQLFORMAT ansiconsole, HEADING ON, FEEDBACK ON, SERVEROUTPUT ON SIZE UNLIMITED, DEFINE ON, VERIFY OFF (shown as "Ran as" instead), WHENEVER SQLERROR CONTINUE.
    - **Postgres defaults:** `\x off`, aligned, border 1, linestyle unicode, footer on, ON_ERROR_STOP off, ON_ERROR_ROLLBACK off, ECHO_HIDDEN off. The pager is always off.
    - **MariaDB defaults:** vertical output off, auto-vertical off, binary-as-hex on, warnings on, `delimiter ;`, abort-source-on-error off.
    - **mysql startup options** (`--vertical`, `--auto-vertical-output`, `--binary-as-hex`, `--abort-source-on-error`) stay settings. Changing one writes a comment block such as `-- vertical output: on (--vertical)`; there is no new typed syntax.
    - **Read-only values.** Values Jnana owns can't be changed: AUTOCOMMIT, `_USER`, the pager, and the mysql client's fixed table format.
    - **Sideways scrolling.** Each block scrolls sideways on its own, and ⇧-scroll works over a block.
    - **Reset to defaults** resets settings and COLUMN formats. It keeps defined variables (DEFINE, `\set`) unless the user ticks the box. Bind variables are never touched.
    - **Changing a default in Preferences** affects new terminals only.
    - **No key-hint bar.** Its hints move into the welcome lines and HELP / `\?`.
    - **The commit gate** sits inline under the block that opened the transaction, not pinned at the bottom.
    - **The Settings button** in the status header shows how many settings have changed (e.g. "2 changed").
    - **Typed SET commands** update the settings view live, and count as changed just like changes made in the view.
    - **Ways in:** the status header's Settings button, and ⌘K "terminal set" (Terminal settings, Reset terminal settings to defaults, Preferences › Terminal, New terminal ⌃`).
15. **Live test answers (project owner, 5 Dec; docs/testing/phase6-terminal-live.md).**
    - **Read-only PL/SQL stays a write.** An anonymous block or EXEC that the classifier can't prove read-only (even `dbms_output.put_line`) opens the commit gate, as any unclassifiable statement does.
    - **`WHENEVER SQLERROR EXIT` stops without committing.** On an error it stops the rest of the script or input and rolls back. It never commits implicitly, and the block says so. `EXIT COMMIT` in the clause is not honoured either; the terminal never commits on its own.
    - **Postgres notices are shown.** `RAISE NOTICE` / `WARNING` print above the result as psql prints them (`NOTICE:  …`, `DETAIL:`, `HINT:`), also when the statement then fails. This needs a vendored sqlx-postgres 0.9.1 that keeps notices (owner's choice over a log hook).
    - **Oracle `LOAD` doesn't commit (owner, 5 Dec).** Unlike SQLcl, the loaded rows stay in the open transaction, shown by the `txn` pill and kept behind the commit gate. A commit there would also commit the session's other pending work and get around the gate. psql `\copy` and mysql `LOAD DATA` commit only when no transaction is open, as their clients do.
16. **Terminal look (project owner, 5 Dec; canvas Dcjn6nPmQErXrEgV82Q7vx, row 6.14 D and 6.13). The owner first picked C, then D.**
    - **The context sits before the cursor, on the line you type on:**
      - Joined pills: the engine with its short version (`pg 16`, `maria 11.4`, `ora 23ai`), then `user@db` (plus `/schema` when it isn't the default).
      - `txn N` (ochre) or `aborted` (red, Postgres only), only while one applies; `prod` (red) on Production.
      - The pills take at most a third of the columns. Collapse order: user@db becomes db, then the db pill becomes an icon.
      - The engine pill with its version never collapses on the live line (owner, 5 Dec, after a live check: "it should always show up").
    - **One cursor on every engine:** `❯` (danger tone when aborted) replaces `shop=>`, `MariaDB [shop]>` and `SQL>` on screen.
      - Continuation lines get a muted `❯` aligned under it, and long input wraps with a hanging indent.
      - Files (tee, SPOOL) keep the client-native prompt.
      - Prompt-setting commands stay unsupported.
    - **Status and timing** (or the running hint) sit at the right end of the input line, and the input wraps before them.
    - **Past blocks** keep the same prompt, dim and compact.
    - **Transaction rail:** in the gutter, ochre while a transaction is open, red from the statement that aborted it.
    - **Status header:** host and session id, plus "In transaction · N writes · open …" while a transaction is open.
    - **Highlighting:**
      - Past statements keep the editor's SQL colours.
      - Results are coloured by type in the client's own layout. "Colour results" is on by default; off removes only the value tones.
      - Messages are styled by kind.
    - **Table rules** are hairlines tight under the header. An ok block's mark is a success-tone dot.
    - **Built and approved:** the owner checked it live on build da190dd ("Looks good", 5 Dec).
17. **Active-tab line (project owner, 5 Dec; canvas Dcjn6nPmQErXrEgV82Q7vx, rows 6.15 A and 6.16).** The owner: "make it blue so that we can easily see which tab is active", then "do the same for connection active tab too".
    - **The line:** the active tab in the documents bar (query, terminal and history tabs) and the active connection tab get a 2px line at their bottom edge. It sits on the strip's 1px bottom hairline and covers it under that tab, so the strip's bottom reads as one line that thickens under the active tab.
    - **Colour:**
      - Both lines take the front connection's environment (owner's canvas comment, 5 Dec): `danger` on Production, `warning` on Staging, `primary` on Local. `muted_foreground` while the window isn't active.
      - Development is blue for now (open point).
      - The window-wide 2px Production rule is removed: "let us not use full line for production, we will keep it limited to the active tab".
    - **Unchanged:** the tab style (TabVariant::Tab), the 32px rows, the fill and the close button. The kit's Underline variant (6.15 B) was not chosen.
    - **Width:** the line spans the tab's full outer box, side hairlines included. On a question about the line looking wider than the tab, the owner kept it.
    - **Built and approved:** the owner checked it live on build fcc99f3 ("Looks good", 5 Dec).

## Steps

1. **Plan and mockups (orchestrator and the design agent).** A new canvas, built only after the project owner approves it.
2. **Engine console layer** (db-owner, `crates/db`):
   - a meta-command parser and dispatcher per engine;
   - statement completeness per engine;
   - text result formatting per engine;
   - shell-escape refusal.
3. **Terminal tab** (new `crates/terminal`; owner to be chosen):
   - prompt, input editor, completion, history search;
   - blocks, copy actions, the status header;
   - file references.
4. **Shell integration** (shell-owner): the tab kind, the shortcut, palette actions, the pool strip entry.
5. **QA:** live tests on all three engines, visual check at 2x, app tests.

## Tracker

| Step | State |
|---|---|
| 1 Plan and mockups | Approved 4 Dec (https://claude.ai/artifact/L7Nf4taz5kkwGMeS5z1iPc); Refused artboard updated for decision 10. Commits: ad37ebb, 68e5586, 79f57dd, 3b400e6, f94ee0b, 0f9fde7, 76cd34f |
| 2 Console layer | Done, tests pass; merged in #77. `jnana_db::console` (meta-commands per engine, refusals, file commands, per-terminal settings and snapshot/restore, `ConsoleDefaults` per engine), terminal connections (`Connection::open_terminal`), the Oracle LIMIT → FETCH FIRST rewrite. Commits: 37b39d5, 3f7af34, 9eb7699, 0a1841c, caec476, 5da2ded, 77e30c9, 3a9fd8e, 042e21a, 68d7b98 |
| 3 Terminal tab | Done, tests pass; merged in #77. `crates/terminal`: prompt, editor, completion, ⌃R search, blocks, copy actions, status header, settings sheet, file references, per-terminal saved state. Commits: 67fa1a6, 2e458f5, 00a0187, 1b60083, 1c01877, 06b58e6 |
| 4 Shell integration | Done, tests pass; merged in #77. Tab kind in the strip, `` Ctrl+` `` new terminal, palette actions, pool popover entries, Preferences › Terminal (defaults per engine), session restore. Commits: 3617f29, bfc812d, efef0de, cf61917, 4791cbd |
| 5 QA | Done 4 Dec except the visual check; merged in #77 (554a1d0). Workspace tests, app tests and live tests on all three engines pass (fixes 68555c4, 3cab030, c08cb22; palette_focus failed once, then passed 20 of 20). Debug app runs with no missing assets. Not done: the 2x visual check on macOS, because `ui-shot.sh` needs Xvfb |
