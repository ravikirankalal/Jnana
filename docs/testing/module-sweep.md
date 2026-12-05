# Module sweep (5 Dec 2026, after 0.1.0-alpha.9)

The project owner asked to test the app module by module and fill the gaps. Branch `qa/module-sweep`.

## How it runs

1. **Coverage audit and gap fill, per owner, in parallel.** Each owner maps its crate's features (the PHASE docs, DESIGN.md, the code) to the tests that cover them, writes the missing tests for the behaviour that matters most, and fixes the real bugs those tests find. It runs `test-<crate>` through the build service at the end.
2. **Automation, slice 2** (terminal-owner): MCP tools for query tabs, the results grid, the explorer, the palette, Preferences, Result history, Activity and window screenshots, so the running app can be driven module by module on macOS.
3. **App QA, module by module**, on Postgres, MariaDB and Oracle, through the automation tools. Defects go to their owners.

## Results

| Module | Owner | Before (tests) | Gaps found | Tests added | Bugs fixed | State |
|---|---|---|---|---|---|---|
| db | db-owner | 310 + live | type decoding, cancel mid-stream, splitting edge cases, the verb after a CTE, completion quoting, introspection after DDL and uncommitted state untested; FakeMeta could not fail | 8 (5 live) + FakeMeta failure API | 6: MySQL binary shown as text; Oracle BLOB as a locator; Oracle cancel between fetches ended "complete" and hung the session (oracle-rs patch 29); PostgreSQL nested comments split; `first_keyword` returned WITH; MySQL completion left reserved words bare | done: 310 unit, 28 live pass; 100k scale test 11.8 s |
| query, activity, history | query-owner | 112 / 3 / 31 | timeline day headers after groups, Compare alignment, Activity row alignment, Pin shortcut, cell right-click | 32 / 5 / 10 | 4: a new day's run sat under "Today" after a group; Compare numbers left-aligned; Activity time and pid off-centre; Pin column had no shortcut (now ⌘⇧P) | done: 144 / 8 / 41 pass |
| explorer, palette | explorer-owner | 19 + palette | | | | running |
| terminal | terminal-owner | 38 | ⌃R search and the settings sheet untested; path completion of folders and dot files; duration rounding; the empty terminal's version line | 10 (8 unit, 2 headless) | 4: ⌃R and settings-filter keys went to the prompt; `sub//`; "60.0 s"; version line | done: 46 unit, 7 headless pass |
| automation | terminal-owner | 3 | tools covered only the terminal | 21 tools + unit tests | 1: plain build used a test-only accessor | committed; live QA after the full build |
| ui, connections, app, scripts | shell-owner | 18 / 34 / 110 / 22 | keymap conflicts, light/dark token parity, profile persistence, dialog input edge cases, gear placement and overflow, Preferences persistence, SQL token colours, status-bar segments, scratch location, History meter | 5 / 25 / 60+ / 10 | 8: dialog timeout panic; IPv6 `[::1]5432`; gear past the window edge with 14 tabs; numbers and DESC wrong colour; Ln/Col on non-editor tabs; empty status segments took space; scratch row showed the file id; History meter track in the accent | done: 23 / 59 / 121 lib + all app tests / 32 pass. Open: the connection dialog doesn't scroll to Safety on Edit (needs a mockup) |
| App QA (all engines) | qa | | state-level run on PG, MariaDB, Oracle (screen locked, so no frames): connections, query tabs, cancel, grid, CSV export, PG edit mode, large results, Result history, terminal transactions, Activity pass | | 6 found: D1 Oracle query tabs don't auto-commit (high); D2 a DBMS_OUTPUT-only block counts as a write; D3 MariaDB SQL export quotes binary; D4 notices missing from the tab; D5 clipboard CSV writes NULL; D6 Oracle INSERT export quotes a lowercase table name. Fixes in progress | visual checks pending unlock: screenshots, badge, plans, raw, palette scopes, inspector, ⌃R, tabs, edit mode on MariaDB/Oracle |

## Visual run (Linux, Xvfb at 2x, debug build from this branch)

The real app was driven with the automation socket and `script/ui-shot.sh` while capturing the product page screenshots: Postgres query tab and results, the psql and SQL*Plus terminals, Result history and Compare, the palette's Tables scope, grid editing and Review, a MariaDB result, Activity, and a Postgres plan. Data changed for the History shots was restored to the seed values.

| # | Area | Defect | Severity |
|---|---|---|---|
| D7 | terminal | The failed-transaction banner's copy is garbled: "The transaction failed, so its The transaction of 0 rows can't be committed." | Medium |
| D8 | terminal | That banner is drawn after the `BEGIN` block, above the statement that failed, not after it. | Low |
| D9 | query tab | After the editor text is replaced (automation `editor_set`), the scratch tab showed "`<uuid>`.sql changed on disk" with Reload / Keep mine: a false conflict with its own autosave, and the file named by its id. Check by typing too. | Medium |
| D10 | palette | Recent queries show a scratch run's source as `scratch/<uuid>.sql` instead of "shop-pg scratch". | Medium |
| D11 | history | Compare truncates changed cells ("39797229…  was 39916291.30") while the column has room. | Low |
| D12 | terminal (Oracle) | A PL/SQL block that only calls `DBMS_OUTPUT.PUT_LINE` puts the terminal "In transaction · 1 write" (D2 in the terminal). | Medium |
| D13 | terminal | A long one-line input runs under the duration and time column ("ROWS ONl"); it should wrap or stop short. | Low |
| D14 | activity | Results read "1 rows" (`SELECT CAST(CONNECTION_ID() …)`) and "1 lines" (`-- read DBMS_OUTPUT`). | Low |
| D15 | plans (PG, parallel) | Under Gather Merge, Actual rows look summed over loops (Hash 100,000 for 50,000 customers) while Est. rows are per loop, and a child's time (210 ms) exceeds the root's (112 ms). Check against `EXPLAIN (ANALYZE, FORMAT JSON)` loops. | Medium (check) |
