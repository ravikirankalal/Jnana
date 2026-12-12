# Phase 18 visual QA (2x, Postgres shop)

Build: target/debug/jnana, branch phase18/terminal-form, head 9d1ab6f. Boards could not be rendered locally; compared against docs/PHASE18.md and the board sources in docs/prototype/phase18-terminal/project.

| Shot | Board | Verdict |
|---|---|---|
| 00-start-light | Plan | pass |
| 01-new-terminal-light, 20-new-terminal-dark | Behaviour (new terminal at top), Solo (welcome, keycaps) | pass |
| 02-typing-light | Syntax | pass (keywords purple, `::type` takes keyword colour) |
| 03-short-queries-light | Solo, Blocks | pass; N4 auto-title on unnamed queries |
| 04-wide-light | ResultStyles | race shot, superseded by 06 |
| 05-empty-errors-light | Errors, Shapes | pass; N1 highlight inside error echo |
| 06-wide-light | ResultStyles | pass; N2 long query clipped, N3 no scrollbar visible |
| 07-long-light | Behaviour (follow) | pass, enter scrolls to bottom |
| 08-autocomplete-light, 09-autocomplete-selected-light | Autocomplete, Suggestions | pass, selected row neutral grey |
| 10-txn-aborted-light | Transactions, Behaviour | FAIL D1: bar clipped, prompt out of view after enter |
| 11-txn-bar-bottom-light | Transactions | pass after Ctrl+Down; N5 card narrower than surfaces |
| 12-scrolled-up-light | Behaviour | pass (rolled-back note) |
| 21-types-errors-autocomplete-dark | DataTypes, Errors, Autocomplete | pass; N6 bytea not muted, N7 header rule |
| 22-editor-syntax-dark | Syntax (editor) | FAIL D3: "Quoted" identifier drawn in string colour |
| 23-quoted-ident-dark | Syntax (terminal) | pass, quoted identifier in ink |
| 30-agent-code-run-dark | Agent, CodeRuns | pass |
| 31-agent-approval-dark | CodeRuns, Behaviour | FAIL D2: view not following appended blocks |
| 32-agent-write-follow-dark | Writes, Behaviour | FAIL D2 |
| 33-agent-dryrun-bottom-dark | Writes, AgentHeavy | pass; N8 margin tag truncated |

## Pass 2 (build 0f8192f)

Pass-1 retakes (`<num>-after-<theme>`): D1 (10/11), D2 (31/32/33, agent-failed-run), D3 (22 dark and light), N1, N3, N4, N8, N9 all FIXED. Still open: N2, N5, N6, N7.

| Shot | Area | Verdict |
|---|---|---|
| 40/41-multiline-light | Continuation indent | pass (hanging indent under first-line text; spec says two characters, confirm) |
| 42/43-narrow-light | Narrow layout (~550 px) | FAIL: header, tab strip, query line, prompt placeholder and status bar clipped |
| 50/51-typing-*-dark (mp4 + frames) | Agent typing animation | FAIL: text not painted char by char; header appears only at the end; cap OK; order safe |
| 60-ask-to-run-dark | ask_to_run card | pass |
| 61/62/62b-declined-dark | Decline | FAIL: Activity says "ran" for a declined statement; no trace in terminal |
| 63/64 approval card | Real run card | partial: "Dry run None:" copy, DO block "Changed 0 rows", Allow line under previous block |
| 65 delete/DDL | DDL | pass (dry run, then ran) |
| 66/67 Run anyway, refused | Delete without WHERE | partial: agent text says Allow, UI says Run anyway; Cancel labelled Refused/error |
| 68/69 running, cancelled | Cancel | partial: error-red text on neutral Cancelled tag; counted as failed |
| 70/71 scrolled-up before/after | Follow rule | pass: view did not move when the agent's output arrived |

Re-run on the 15:17 binary (typing takes 2 s, painted every frame):

| Shot | Area | Verdict |
|---|---|---|
| 50/51-typing-* (mp4 + 8-frame sheets) | Agent typing animation | pass: text grows steadily, title and reason from the first frame, about 2.0 s for 41 and 280+ characters, result only after the last character |
| 80-agent-panel-wrap-dark | Agent panel | FAIL: "1 agent terminal is finished" drawn one character per line (shell-owner) |
| 81-commit-bar-agent-dark | Transaction open after an agent write | note: header, tab badge and txn chip show it, but no Commit bar until the agent waits |
| 82-commit-wait-dark | Commit bar with wait_transaction | pass; card says "Claude Code" while the agent is Ravi5Bot |
| 83-commit-rolledback-dark | Roll back | pass ("Rolled back ... by you") |
| 84-mariadb-dark | MariaDB | pass (mysql-style table); header chip said "Running code" after completion |
| 85/86-oracle-*-dark | Oracle | pass (error surface and SQL*Plus-style result) |

## Final verdict, pass 3 (build 16824d8, dark, Postgres shop-dev)

| Item | Shot | Verdict |
|---|---|---|
| Declined statement leaves "Not run. You chose Don't run" (61) | 61-v3-dark | pass |
| Activity "asked you to run" after decline (62) | 61-v3-dark | pass |
| Approval card Dry run row has no "None:" (63) | 63-v3-dark | pass ("Not possible: A DO block can't be dry-run...") |
| Activity row "wants to run ..." (63) | 63-v3-dark | pass |
| "You chose Allow" under the block; no "Changed 0 rows" on DO (64) | 64-v3-dark | pass |
| Cancel of Run anyway says Cancelled (67); agent told "chose Cancel ... didn't run" | 67-v3-dark | pass (wording is "Cancel on Jnana's question", not "Run anyway or Cancel") |
| Cancelled block muted, Esc counted as Stopped not failed (69) | 69-v3-dark | pass |
| Agent panel finished line is one line (80) | all v3 shots | pass |
| Narrow 550 px: status on meta line, header icons kept, status bar fits (42) | 42-v3-dark | partial: see defects |
| Waiting counts clear after answer | 64/67/69-v3-dark | FAIL: card keeps "(0 done, 1 waiting)" |
| Step label "cN · step N" | 64/66-v3-dark | FAIL: reads "step 4" |
| Header chip after MariaDB/Oracle run (84/85); N2, N5, N6, N7 | none | not re-checked this pass |

## Pass 4 (build 16:01, head c3f9f93, 2x, Postgres shop-dev)

| Case | Shot (docs/screenshots/phase18/) | Verdict |
|---|---|---|
| A04 Don't run: card without "waiting" | A04-pg-dark-v4 | PASS |
| A05 Allow: card without "waiting", label "cN · step 1" | A05-pg-dark-v4 | PASS |
| A06 Cancel: card without "waiting" | A06-pg-dark-v4 | PASS (agent result wording still "The user chose Cancel on Jnana's question", query-owner) |
| A07 Esc: card "1 not run", not failed | A07-pg-dark-v4 | PASS |
| A09 late Allow: "cN · step 1" | A09-pg-dark-v4 | PASS (card shows no "1 done" count; minor) |
| I08 at 550 px: bar wraps, buttons fold, prompt "Type SQL" | I08-pg-dark-v4 | PARTIAL: wrap, fold and prompt PASS; tab strip still collapsed to "T" (active tab name missing), agent bar still clipped ("Read ar", name chip hidden) |
| T01 | T01-pg-dark-v4, T01-pg-light-v4 | PASS |
| T04 | T04-pg-dark-v4, T04-pg-light-v4 | PASS |
| T10 | T10-pg-dark-v4, T10-pg-light-v4 | FAIL: `"id"` drawn in a colour (dark teal-green, light olive) while `"Customer Id"` and `"customers"` are ink |
| T13 | T13-pg-dark-v4, T13-pg-light-v4 | PASS |
| T15 | T15-pg-dark-v4, T15-pg-light-v4 | FAIL: raw command tags "INSERT 0 3", "UPDATE 1", "DELETE 1", "DROP TABLE" instead of "Inserted 3 rows", "Updated 1 row", "Deleted 1 row" |
| T16 | T16-pg-dark-v4, T16-pg-light-v4 | PASS (shows "DO", no "Changed 0 rows") |
| T17a | T17a-pg-dark-v4, T17a-pg-light-v4 | PASS |
| N2 echoed long statement clipped without ellipsis | T04-pg-dark-v4, T10-pg-dark-v4 | FAIL (still clipped at the right edge) |
| N5 failed-transaction bar | N5-pg-light-v4 | FAIL: copy garbled "The transaction failed, so its The transaction of 0 rows can't be committed."; bar still narrower than the result block |
| N6 bytea muted | N6N7-pg-light-v4 | FAIL: `\xdeadbeef` in ink, not muted |
| N7 0-row header rule | N6N7-pg-light-v4 | PASS |
| Strip chip on MariaDB and Oracle | none | not re-checked (the agent daemon was connected to the Postgres app only) |

## Pass 5 (build 16:44, head b1b0cb6, Postgres shop-dev, 2x)

| Case | Shot | Verdict |
|---|---|---|
| I08 at 550 px, dark | I08-pg-dark-v5 | PASS: front tab in view with its name; strip keeps name, state and menu while the sentence is dropped. Minor: status bar left reads "PostgreS" (version text cut) at that width |
| T10 `"id"` in ink, dark | T10-pg-dark-v5 | PASS |
| T10 `"id"` in ink, light | T10-pg-light-v5 | PASS |
| T04 / N2 wrap with hanging indent, no clipping, dark | T04-pg-dark-v5, N2-pg-dark-v5 | PASS |
| N5 failed-transaction bar, light | N5-pg-light-v5 | PASS: "its UPDATE of 2 rows can't be committed", bar full width |
| N6 bytea muted, light | N6-pg-light-v5 | PASS: `\xdeadbeef` is the muted grey, same as "(1 row)" |
| A09 late Allow, dark | A09-pg-dark-v5 | PASS: "c53 · step 1", "Ran after your OK", card "Code run c53 completed at 17:11 · 1 step (1 done)" (minor: 17:11 vs the block's 17:12, since the run ended while waiting) |
| Strip chip on MariaDB and Oracle | none | not re-checked (agent bridge not brought up on those connections) |
