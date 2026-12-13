# Phase 19: permissions, statuses and the new palette

Phase 19 builds what the user approved on 13 Dec 2026 ("Approve, build it") on the master terminal canvas, "Jnana phase 18: terminal form" (https://claude.ai/artifact/Nt9tfswtY1iYywgfT8GU7d). The changes are on the Permissions board (`allow`), the Syntax board and the Redesign and Editing boards. Branch `phase19/permissions`, after `phase18/terminal-form`.

Unlike Phase 18, this phase changes behaviour. An agent no longer gets two prompts for one decision (Allow, then Commit). An agent's statements never join the user's transaction.

## Why
QA of Phase 18 showed that Allow and then Commit asked twice for one decision. The margin carried too much (the step line, tags, a ✓ beside the duration). Function names and Rolled back shared the same rose colour. The violet keywords looked bad.

## Decisions (user, 12–13 Dec)
| # | Decision |
|---|---|
| 1 | **One connection, one transaction** (option 3). While the user's transaction is open in the tab, an agent's write waits: its card has Allow disabled and the Commit bar names the agent. |
| 2 | Keywords are **sky** (option D). Table names get their own colour, lime-olive. Functions are ink. |
| 3 | The agent's annotated rows use the agent's blue, not ochre. |
| 4 | Results get a one-click copy split button, with a format menu. |
| 5 | The canvas is the master blueprint for the terminal (recorded in `CLAUDE.md`). |

## Build contract

### A. Syntax palette (theme `highlight.syntax`; terminal and SQL editor)

| Role | Dark | Light | Weight / style |
|---|---|---|---|
| Keywords, booleans, the type after `::` | `#7CC4F2` | `#16679F` | 600 (the type after `::` at normal weight) |
| Table names (`type` capture) | `#C3D17A` | `#5C6B10` | 600 |
| Functions | ink | ink | 600 |
| Strings, numbers, variables | `#D8C4A2` | `#7D6A4F` | |
| Comments | `#7A808C` | `#7C818A` | italic |
| Operators, punctuation | `#9AA0AB` | `#5B616C` | |
| Columns, aliases, quoted identifiers | ink | ink | |

No syntax colour may repeat a state or kind colour: Rolled back rose, Schema violet, Code block cyan. A test checks this.

### B. Margin: who, when, state
- **"You"**: a round person badge in neutral ink. **Agents**: a bot-face badge in the agent's primary. No letter initials.
- The `cN · step N` line is gone. The agent's name opens the step (ShowStep), with a dotted underline.
- The Dry run, Ran after your OK and Always allowed tags leave the margin. The line under the result already says them.
- **Run time**: ◷ in steel blue (`#8FB0D6` / `#3E6795`), beside the clock time. It never carries a status, and there is no ✓ next to the ms.
- **Titles and reasons** sit in the body above the query, never in the margin. A user statement shows Jnana's generated name as its title; a name the user gave wins. BEGIN, COMMIT and ROLLBACK are never named.

### C. Statuses
**Writes** carry a 2 px side bar at the margin's edge:

| State | Bar | Margin line |
|---|---|---|
| Inside an open transaction | ochre | ○ Uncommitted (ochre) |
| Committed | ochre | ✓ Committed (green) |
| Committed by itself (outside a transaction, or an agent's write on Allow) | ochre | ✓ Autocommitted (green) |
| Rolled back | rose `#E79BB8` / `#A1366A` | ↺ Rolled back (rose); body at 0.6 opacity |
| Failed | red | × Failed |
| Earlier write in a failed transaction (PostgreSQL) | red | × Can't commit |

**Reads** have no bar:

| State | Margin line |
|---|---|
| Outside a transaction | ✓ Autocommitted |
| Inside the user's open transaction | ○ In transaction (ochre ring, muted words); the line goes once the transaction ends |
| Failed | × Failed |
| Running | spinner, time counting up |
| Waiting for the user | ochre ring, Waiting for you |
| Not run | ⊘ Not run, with the statement struck through |
| Cancelled | ⊘ Cancelled |
| Refused | ⊘ Refused (ochre) |

"You chose Deny" is shown in red. Statements after it say why they didn't run.

### D. Agent prompts: one per kind
- The kinds are Edit (ochre), Delete (red), Schema change (violet `#BFA5F2` / `#6A44B5`), Code block (cyan `#67C6CF` / `#0F7680`) and Production (red, with the connection's name typed). Each shows its word, never colour alone.
- The card asks only who, what kind and where. The statement, name and step are on the agent's line above it, and the dry run's outcome is in the agent's block.
- **Allow** and **Always allow** (and Read and write) let a write run; they never commit it (the user's decision, canvas P8, P12, P25, WR1–WR2). An agent commits the way the user does: by its own Autocommit mode per terminal, starting from the connection's setting, set with `open_terminal { autocommit }` or `set_autocommit` (a step with its reason; refused with `transaction_open` while its own transaction is open; never the connection's setting or the user's checkbox). On: Jnana appends `COMMIT;  -- committed by Jnana · Autocommit · time` where the session would leave the write open. Off: no COMMIT; the agent's run follows Confirm commits (`UserSession::set_manual_commit`), so the write opens the agent's own transaction (`opened_by: agent`, `next: COMMIT`, no Commit bar), and its COMMIT or ROLLBACK joins a one-write block. The strip says "Autocommit" or "Manual commit"; `list_tabs`, `open_terminal` and `run` answers carry `autocommit`. There is no separate Always allow commits. Agents never get a Commit or Rollback prompt.
- An agent's failed write rolls back its own transaction.
- `run` answers `approved` (committed), `declined` or `no_answer`.

### E. The user's transaction
- **No Commit bar for the user's own transaction** (the user's call, canvas P1, P3, P9, P12, P16, P23, TX1, TX3; it was a standing summary bar). The bar (`render_gate`, `commit_bar`) shows only while an agent waits on the user's transaction (a held agent write, or its `wait_transaction`), as before: who waits and for what, Roll back (with its countdown) and Commit. Otherwise no bar and no buttons, Confirm commits on or off, failed too. The prompt margin keeps its transaction tag and adds a muted count line under it ("2 writes · 3 rows", "writes not counted"; red "1 write · can’t commit" when aborted; `txn_count_line`), and in the automatic rollback's last minute only a rose "rolls back in 0:42" (`rollback_countdown`, repainted each second). The user ends it by typing `COMMIT;` or `ROLLBACK;` ("typed by you · time" on the joined line). The status bar's "Transaction open" brings the terminal forward, scrolled to its prompt and focused (`TerminalTab::show_transaction`).
- **Option 3:** while the user's transaction is open, an agent's write waits. Its card shows Allow disabled. The bar reads "{agent} is waiting for your Commit or Roll back · {title}". The agent is told `waits_for_user`, and the write can run once the user commits or rolls back and then allows it. The agent's reads still run and say In transaction.
- **A failed transaction (PostgreSQL):** the bar says Transaction failed and offers Roll back only. Earlier writes show × Can't commit, and later statements are refused. MySQL and Oracle fail only the statement.
- The Roll back button is rose.

### F. Results
- **Copy:** a split button in the top-right corner of the result box, shown while the result is hovered or focused.
  - ⎘ copies in the chosen format.
  - ▾ opens the format menu: TSV (the default), CSV, Markdown table, JSON (array of rows), SQL INSERT (into the query's table) and Plain text (as shown), with an Include header row toggle.
  - The format is remembered per tab for the session.
  - After a copy, the button shows a green ✓ and "Copied as TSV" for 1.5 s.
  - ⌘C on a focused result does the same.
- **Annotated rows:** rows the agent marks use the agent's blue:
  - a wash of `primary` at 20 % (dark) or 12 % (light);
  - a 3 px left edge in `primary`;
  - semibold ink text.
- The agent's note sits in a faint agent-tint box with the bot badge, under the result (its own or the user's), and also under a user's error.

## Build notes
- **Accents.** Run-time steel blue, rolled-back rose, Schema violet and Code block cyan live in `jnana_ui::Accent` (`crates/ui/src/accents.rs`). Like `engine_color`, they are a documented exception to "tokens only".
- **Marks.** `AgentMark` is now a bot face everywhere (the Agent page, Activity and the legend as well as the terminal), so an agent looks the same on every page. `YouMark` is new.
- **Statuses.** `block::txn_state` takes the block, whether it writes, and the transaction after it, and returns the margin's state and the write's bar. It is pure and unit-tested.
- **Dry runs under option 3.** While your transaction is open, the agent's dry run still runs first, inside a savepoint (14e), which is rolled back. Only the real run waits for your Commit or Roll back.
- **Committing allowed writes.** Jnana appends `COMMIT` to an allowed write under Confirm commits and on Oracle (`commits_on_allow`). Elsewhere the session commits each statement by itself. It never appends one when the agent's SQL holds transaction control.
- **Dotted underline.** The canvas draws the agent's name with a dotted underline. GPUI's underline is solid or wavy, so it is solid, in the faint rule colour.
- **Preferences.** Preferences › Agents › Always allow drops the agents' Commits column. Your own Commits allowance stays.

## Live QA (13 Dec), decided and fixed
- **No outcome lines under a result** (the user). "Changed 1 row in …", "Saved · committed … by …", "Ran in … and committed." and "Rolled back. Nothing changed in …" are gone from the terminal and the canvas. The margin's state says it, and the result shows the count. The agent's answer still carries `transaction_end`.
- **One copy control per result** (the user). The selected block's bar is Open in grid and ⋯. Its Copy ▾ is gone, because the result's ⎘ ▾ copies. ⋯ keeps Copy statement and Copy both.
- **Allow looked disabled.** The kit's custom button rests at a 20 % tint. Allow, and the failed bar's Roll back, are now solid at rest. A held Allow keeps the kit's disabled look.
- **Jnana's COMMIT is Jnana's.** The COMMIT appended on Allow stays in the write's block, as `COMMIT;  -- committed by Jnana`, instead of becoming a block of the agent's. The transaction's end credits "Jnana, on {agent}'s Autocommit" (Jnana commits an agent's write only under its Autocommit).
- **The agent's shown name.** "By" lines use the agent's registered name (Qa19Bot), not its client (Claude Code).
- **Committed, not Autocommitted, when your Commit saved it.** An agent write in your transaction (before option 3) said Autocommitted. Now Autocommitted means only a write committed on Allow.
- **Option 3, checked live.** The agent's write waited with Allow off. After the user's Commit, Allow ran it and it autocommitted. Fixes from that run:
  - The COMMIT Jnana adds is now marked as Jnana's outside dry runs too ("committed by Jnana").
  - The Commit bar sits under the user's last write, not under the agent's rolled-back dry run, and is never faded with it.
  - "Waiting for you" shows once: on the agent's line, with the card's margin empty, as on the canvas.
  - The agent hears a transaction the user opened and wrote in as the user's (`opened_by: "user"`): it must not COMMIT or ROLLBACK it, and its write waits.
  - The card's message says "Don't allow" and that a write may wait for the user's transaction.
  - `list_tabs` names the agent that opened a terminal after a restart.
- **No preview SELECT in a dry run** (the user). The dry run is the write itself, undone (BEGIN … ROLLBACK, or a savepoint inside a transaction). Its row count is what the card and the agent are told.
- **No automatic dry run** (the user). The live run showed the dry run failing on a fresh agent terminal while the user's transaction was open, and the card held anyway. Now Jnana never dry-runs an agent's write on its own: not on Ask before writes, not under Always allow, not on Read and write, and Production's "Try it first?" step is gone. Nothing of the agent's runs before the user's answer. The agent's own `dry_run` tool stays, drawn as before; a `BEGIN … ROLLBACK` the user types keeps the Rolled back bar. Agent instructions, tool descriptions, `check`, the access-level texts and Always allow's tooltip no longer promise a dry run.
  Checked live on the release build: a write on Ask before writes showed its card with nothing run, and Allow ran `UPDATE…; COMMIT;` as one block. With the user's transaction open, the agent's write waited on a held card with nothing run; after Commit, Allow ran it on the same connection, with no refusal.
- **The agent's tab title** read "Claude Code · Terminal 5" (the client's name) while the Agent page said "Qa19Bot · Terminal 5". Fixed: the tab uses the registered name.
- **One prompt for a held write** (the user). While your transaction is open the agent's write shows no card: only the Commit bar says "{agent} is waiting for your Commit or Roll back". Once it ends, the write is evaluated again: it runs when always allowed (or on Read and write), else its card comes. Stop, closing the tab and 10 minutes cancel it; so does stopping its code run (`stop { run }` or the Stop code run button, live QA D7): the Commit bar's line goes at once and no card comes after Commit. While it waits, the agent's reads run at once, in the user's transaction (D3); a second write is refused (`transaction_open`, "your earlier write waits for the user's Commit or Roll back"). The Commit bar's line names the write by the name the agent sent (D2).
- **The agent's own transaction is the agent's to end** (the user, 13 Dec, C8). A transaction the agent opens itself (its BEGIN or START TRANSACTION, allowed on its card) and the user wrote nothing in is the agent's, Confirm commits on or off (`TerminalTab::agent_own_txn`): no Commit bar for the user on it, its later writes go into it (not held, no COMMIT appended), and its own `commit;` or `rollback;` runs and ends it (never held for the user), answered with `blocks` and `transaction: {open: false, ended: "committed"}`. While it is open, `transaction` says `opened_by: "agent"`, `waits_for_user: false`, `next: "COMMIT"`. Jnana's automatic rollback of idle transactions still applies. The user's own transaction stays the user's.
- **Always allow covers BEGIN** (C8). Transaction control that writes nothing (BEGIN, START TRANSACTION, SAVEPOINT, RELEASE, ROLLBACK) no longer hides an input's kind (`AllowKind::of_script`), so `begin; update …` is an edit: Always allow edits runs it, and its card offers Always allow. COMMIT stays a kind of its own.
- **A held COMMIT says it didn't run** (C8). An agent's `commit;` alone that Confirm commits holds (a transaction that isn't its own) answers `status: "not_run"`, `blocks: []`, the message and `next: "wait_transaction"`; codemode counts it not run, never done.
- **A one-write transaction of yours reads as one block** (the user, canvas P12, P13, P14, TX4). When your transaction holds exactly one statement, a write, and its end comes right after it (the Commit bar's Commit or Roll back, or a typed `commit;` / `rollback;` / END / ABORT), the end joins the write's block (`block::join_txn_end`, called from `TerminalTab::finish`). The end's SQL is the block's last input line, with "your Commit · HH:MM:SS", "your Roll back · HH:MM:SS" or "typed by you · HH:MM:SS". Its statement and output follow the write's (UPDATE 1 / COMMIT). A BEGIN you typed just before the write joins as the first line ("typed by you · time"), with Autocommit ticked or not. Jnana's own rollback (Auto-rollback, a lost session) after one write joins as `ROLLBACK;` with "rolled back by Jnana · why · time" (`block::join_jnana_rollback`; not one of the block's statements; the separate "Rolled back automatically" line isn't drawn again). The margin is the write's who, time and run time, then the outcome (Committed, or Rolled back). The data is merged too: `read_terminal` sees one block, with its `statements` including the end and a `joined` list (sql, note, by). Anything more stays as separate blocks: a second statement, a read in between, a failure, BEGIN with no write or two writes, an agent's held write, an agent's transaction. Saved blocks from before load as they were (`joined` defaults empty).
- **An agent's one-write transaction is one block too** (the user, canvas P14). The agent's BEGIN (its own block, or sent with the write), exactly one write, then its own COMMIT or ROLLBACK (same run or a later one, nothing between) join as one agent block: BEGIN and the end with "sent by {agent} · HH:MM:SS"; the margin is the agent's, then Committed (never Autocommitted inside its own BEGIN; Uncommitted until then) or Rolled back, faded. Jnana's automatic rollback after its one write joins as for yours. Same exclusions (a second statement, a read or your block between, a failure, a dry run, ROLLBACK TO, an end by someone else). The run that ended it answers with that block (`Block::folded` keeps the folded blocks' numbers, so `read_terminal` since one of them finds it; the block JSON has `joined` and `folded_blocks`), and its `transaction` is `{open: false, ended: …}` as before.
- **Joined and added lines end with a `-- who · when` comment** (the user, canvas P8, P12–P14, P25, TX4, WR4). Each line of a block's query that isn't one of its statements as typed (a joined BEGIN or end, a line Jnana sent for an agent) is its SQL followed by a SQL comment: `commit;  -- your Commit · 16:12:40`, `rollback;  -- typed by you · 16:20:31`, `BEGIN;  -- sent by Qa19Bot · 16:31:00`, `COMMIT;  -- committed by Jnana`, `ROLLBACK;  -- rolled back by Jnana · left open 5 minutes · 17:47:00`, a dry run's `BEGIN;  -- dry run by Jnana` / `ROLLBACK;  -- rolled back by Jnana` (`Block::line_note`, `block::jnana_line_note`). Lines you or an agent sent on purpose (typed, the Commit bar, the agent's own BEGIN/COMMIT/ROLLBACK) are highlighted SQL, the comment in the highlighter's comment colour, italic. Only lines Jnana sent on its own (its COMMIT after an allowed write, its automatic rollback, a dry run's wrapper and savepoint lines) are faded, whole line; who sent it is the line's `by` (user, agent, jnana), never read from its text. Copy statement, ⌘C's statement and Copy both copy the input with these comments (`Block::input_with_notes`), so it pastes as runnable SQL; `read_terminal` keeps `input` as sent, with `joined` (sql, note, by).
- **A folded block's number still finds it.** Every lookup of a block by a number an agent, Activity or the Agent page was given (Activity's step link, the Agent page's step → block jump, annotate, show_as, rename, export, the run's answer blocks) goes through `TerminalTab::block_by_id` / `block_index` (`block::find_block`): the block with that id, else the block it was folded into.
- **A rolled-back transaction fades whole** (the user, canvas P11). Every block of it (BEGIN, reads, writes, the ROLLBACK) is drawn at the rolled-back opacity, so undone data never looks live (`block::fades`); the end block keeps its state word. Committed transactions don't fade.
- **Deny · Always allow · Allow** (the user). The card's buttons; Always allow no longer names the kind (the card's title and colour do).
- **Autocommit at the prompt** (the user, canvas proposal B). The prompt line ends with an Autocommit checkbox (off Production and read-only), Confirm commits' opposite, applied from the next statement without a reconnect (Edit connection's Confirm commits too). It replaces the terminal's "Always allow my commits" (bar button, strip chip, auto-commit line); the SQL editor keeps that one for now.
- **No Agent mode switch in the terminal header** (the user). Agent mode still turns on through its dialog; to stop an agent there are Release, Stop, Disconnect and Preferences › Agents › Let agents connect.
- **Roll back counts down** (the user, canvas; the bar now shows only while an agent waits, and the prompt margin counts the last minute). The Commit bar's Roll back reads "Roll back · 4:12": the time left before Jnana's automatic rollback (the connection's Auto-rollback, from `UserSession::auto_rollback_in`), repainted every second by the tab's transaction tick. In the last minute it fills rose. No timer with Auto-rollback off. Its tooltip says any statement restarts it.
- **The side line spans the transaction** (the user). From BEGIN to the COMMIT or ROLLBACK that ends it, reads included, in the transaction's tone; reads and BEGIN are never greyed.
- **The agent was told the wrong terminal.** The pending message named another terminal on the same connection; it now names the one showing the card.
- **Not checked live:** the hover reveal and the ▾ format menu (background control sends no hover and can't open kit popups).

## Supersedes
- `PHASE18.md` item 15 (palette) is replaced by A.
- `PHASE18.md` item 6's ochre wash for marked rows is replaced by F.
- `AGENTS.md`'s Allow, then Commit flow and the savepoint dry run inside the user's transaction (14e) are replaced by D and E.
