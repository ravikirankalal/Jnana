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
