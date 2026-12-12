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
- **Allow** runs the write in the agent's own transaction and commits it. **Always allow** for that kind also commits. There is no separate Always allow commits. Agents never get a Commit or Rollback prompt.
- An agent's failed write rolls back its own transaction.
- `run` answers `approved` (committed), `declined` or `no_answer`.

### E. The user's transaction
- The Commit bar stays, for the user's own transactions only (Confirm commits is now about these only). The user can run any number of reads and writes before Commit. The bar is a standing summary (writes, rows), not a question after each write.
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
- **Jnana's COMMIT is Jnana's.** The COMMIT appended on Allow stays in the write's block, marked "added by Jnana", instead of becoming a block of the agent's. The transaction's end credits "Jnana, on your Allow for {agent}".
- **The agent's shown name.** "By" lines use the agent's registered name (Qa19Bot), not its client (Claude Code).
- **Committed, not Autocommitted, when your Commit saved it.** An agent write in your transaction (before option 3) said Autocommitted. Now Autocommitted means only a write committed on Allow.
- **Option 3, checked live.** The agent's write waited with Allow off. After the user's Commit, Allow ran it and it autocommitted. Fixes from that run:
  - The COMMIT Jnana adds now reads "added by Jnana" outside dry runs too.
  - The Commit bar sits under the user's last write, not under the agent's rolled-back dry run, and is never faded with it.
  - "Waiting for you" shows once: on the agent's line, with the card's margin empty, as on the canvas.
  - The agent hears a transaction the user opened and wrote in as the user's (`opened_by: "user"`): it must not COMMIT or ROLLBACK it, and its write waits.
  - The card's message says "Don't allow" and that a write may wait for the user's transaction.
  - `list_tabs` names the agent that opened a terminal after a restart.
- **No preview SELECT in a dry run** (the user). The dry run is the write itself, undone (BEGIN … ROLLBACK, or a savepoint inside a transaction). Its row count is what the card and the agent are told.
- **No automatic dry run** (the user). The live run showed the dry run failing on a fresh agent terminal while the user's transaction was open, and the card held anyway. Now Jnana never dry-runs an agent's write on its own: not on Ask before writes, not under Always allow, not on Read and write, and Production's "Try it first?" step is gone. Nothing of the agent's runs before the user's answer. The agent's own `dry_run` tool stays, drawn as before; a `BEGIN … ROLLBACK` the user types keeps the Rolled back bar. Agent instructions, tool descriptions, `check`, the access-level texts and Always allow's tooltip no longer promise a dry run.
  Checked live on the release build: a write on Ask before writes showed its card with nothing run, and Allow ran `UPDATE…; COMMIT;` as one block. With the user's transaction open, the agent's write waited on a held card with nothing run; after Commit, Allow ran it on the same connection, with no refusal.
- **The agent's tab title** read "Claude Code · Terminal 5" (the client's name) while the Agent page said "Qa19Bot · Terminal 5". Fixed: the tab uses the registered name.
- **One prompt for a held write** (the user). While your transaction is open the agent's write shows no card: only the Commit bar says "{agent} is waiting for your Commit or Roll back". Once it ends, the write is evaluated again: it runs when always allowed (or on Read and write), else its card comes. Stop, closing the tab and 10 minutes cancel it.
- **Deny · Always allow · Allow** (the user). The card's buttons; Always allow no longer names the kind (the card's title and colour do).
- **Autocommit at the prompt** (the user, canvas proposal B). The prompt line ends with an Autocommit checkbox (off Production and read-only), Confirm commits' opposite, applied from the next statement without a reconnect (Edit connection's Confirm commits too). It replaces the terminal's "Always allow my commits" (bar button, strip chip, auto-commit line); the SQL editor keeps that one for now.
- **No Agent mode switch in the terminal header** (the user). Agent mode still turns on through its dialog; to stop an agent there are Release, Stop, Disconnect and Preferences › Agents › Let agents connect.
- **Roll back counts down** (the user, canvas). The Commit bar's Roll back reads "Roll back · 4:12": the time left before Jnana's automatic rollback (the connection's Auto-rollback, from `UserSession::auto_rollback_in`), repainted every second by the tab's transaction tick. In the last minute it fills rose. No timer with Auto-rollback off. Its tooltip says any statement restarts it.
- **The side line spans the transaction** (the user). From BEGIN to the COMMIT or ROLLBACK that ends it, reads included, in the transaction's tone; reads and BEGIN are never greyed.
- **The agent was told the wrong terminal.** The pending message named another terminal on the same connection; it now names the one showing the card.
- **Not checked live:** the hover reveal and the ▾ format menu (background control sends no hover and can't open kit popups).

## Supersedes
- `PHASE18.md` item 15 (palette) is replaced by A.
- `PHASE18.md` item 6's ochre wash for marked rows is replaced by F.
- `AGENTS.md`'s Allow, then Commit flow and the savepoint dry run inside the user's transaction (14e) are replaced by D and E.
