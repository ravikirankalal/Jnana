# Phase 10: agent writes, as drawn

Phase 9 built Ask before writes, the dry-run look and the Production two-step (issue #85). A check of the boards against the build found details still missing. Phase 10 builds them, to the approved boards in `docs/prototype/phase9/` (Approve, AskLevel, DryRun, ProdApprove): no new design.

Branch `phase10/write-approval`, on top of phase 9 (PR #88).

## What it adds

1. **Row counts, structured.** `Block.affected` keeps the rows each write statement changed (`Affected { statement, rows }`, write statements only); `Block::rows_changed()` sums them. The agent's block JSON gains `rows_changed`.
2. **What a write would touch** (`jnana_db::preview`). For a single-table UPDATE or DELETE, `write_preview` gives the `SELECT * FROM table [alias] WHERE …` of the rows it changes (with a row limit: `LIMIT 50`, Oracle `FETCH FIRST 50 ROWS ONLY`; MySQL's own ORDER BY / LIMIT kept; RETURNING dropped) and what SET assigns, with plain literals unquoted. No preview for INSERT, MERGE, WITH, UPDATE … FROM, joins or several tables: the card then shows the count only.
3. **The dry run reads them.** The dry run runs the preview SELECT inside its transaction, before the write: `BEGIN; SELECT …; <write>; ROLLBACK;`. Jnana's lines are recorded on the block (`BlockAgent.added`) and drawn faint, "added by Jnana". `TerminalTab::dry_run_outcome(block, sql)` reads the finished block into a `DryRun`; `RolledBack` now carries a `WriteReport` (`jnana_terminal::write_report`, no UI): verb, table, rows, key column and values (`id`, else the first column; five shown), and each SET change with its current values (three shown).
4. **The card** (board "Its write waits for your OK"):
   - Dry run: "Would update 3 rows in orders: 88102, 88140, 88177. Rolled back; nothing changed." with **Show the rows** (the preview rows under it, eight rows and eight columns at most; `tab/write_rows.rs`).
   - Changes: "status pending → on_hold", one line per SET column.
   - Runs as: "jnana on shop-staging, in its own transaction" (or "…, committed in the same step" on Production; "…, inside the open transaction; you commit or roll it back").
   - Commits (Production), Type (Production), as in phase 9.
5. **The real run's outcome** says the count: "● Changed 3 rows in shop-pg and committed." / "… without asking." / "Changed 1 row in shop-maria."; without a count, phase 9's "Ran in …".
6. **Answer lines** carry the dry run and the time: "You chose Run it · after a dry run that changed 1 row · 17:21", "Run and commit · you typed shop-pg · after a dry run that changed 1 row · 17:42", "Dry run · you clicked Dry run · 17:41". A Production dry run's block header says "· you said Dry run".
7. **The dry run's hatching**: diagonal hairlines over its muted background (a canvas under the block's content).
8. **The Agent page** shows the waiting write as the last Activity line: the statement, "Step 3 · Wants to update", "Dry run: 3 rows. Waits for your OK.", **Don't run** and **Run it** (or **Dry run** for Production's first step). When the run needs the connection's name typed, the button takes you to the terminal instead. The status reads "Claude Code is waiting for your OK", detail "It wants to update 3 rows in Terminal 2" (`AgentState::WaitingOk`; `TerminalTab::approval_summary`).
9. **The status bar** pill: "Claude Code is waiting for your OK on shop-staging", with a warning dot (`AgentSteps::waiting_ok`).
10. **Behind other windows** (`agents/attention.rs`): when Jnana's window isn't active, the window asks for attention (dock bounce on macOS, taskbar flash elsewhere) and a system notification says "Claude Code wants to update 3 rows in Terminal 2 on shop-staging" (macOS `osascript`, Linux `notify-send` when installed; Windows has the flash only). Then Jnana comes to the front as Preferences › Agents allows.
11. **Preferences › Agents**: Staging and No environment set say "Was: Read only" while they are Ask before writes.
12. **A connection's own access**: Edit connection gains **Agents**: "As its environment (…)" or one of the four levels, saved with the connection into `AgentPrefs.per_connection` (the same store Always allow writes). Disabled on Production, which always follows its environment's row.

## Code layout (single responsibility)

| Where | What |
|---|---|
| `crates/db/src/preview.rs` | parse a write into its preview SELECT and SET changes (no I/O) |
| `crates/terminal/src/block.rs` | `Affected`, `Block::rows_changed`, `BlockAgent::added` |
| `crates/terminal/src/write_report.rs` | `WriteReport`, `Change`, `changed_line`, `rows_word` (no UI) |
| `crates/terminal/src/tab/approval.rs` | the card's rows, answer lines, `dry_run_outcome`, `approval_summary` |
| `crates/terminal/src/tab/write_rows.rs` | Show the rows |
| `crates/terminal/src/tab/view.rs` | faint added lines, hatching, the count in the outcome line |
| `crates/app/src/agents/object_tools.rs` | `dry_run_input` with the preview SELECT and the added lines |
| `crates/app/src/agents/approval.rs` | the flow; `WaitingOk` after each card exists |
| `crates/app/src/agents/attention.rs` | attention and notification |
| `crates/app/src/workspace/agent_ui.rs` | the waiting write on the Agent page |
| `crates/app/src/agents/mod.rs` | the status bar pill |
| `crates/connections/src/dialog/` | the Agents field |

## Tests

Written with the code, run in the QA phase: `preview` (update, aliases, expressions, delete, Oracle and MySQL limits, no preview for joins, inserts and CTEs), `write_report` (the card's words, count only without a preview, the run's line).
