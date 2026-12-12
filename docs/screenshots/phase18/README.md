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
