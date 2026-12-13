# Master query list (terminal QA)

The fixed set of statements for live QA of the terminal tab: every margin status, the side line, the prompt margin's transaction line, the Commit bar (only while an agent waits), the agent's cards, its Autocommit, one-write blocks and the held write.

Updated 13 Dec 2026 (before Run 3) for the day's changes: no Commit bar for your own transaction (you type COMMIT/ROLLBACK; counts in the prompt margin), each agent's own Autocommit (Allow never commits), and a one-write transaction's end joining its block with a `-- who · time` comment (faded only when Jnana sent it). Expected results come from the master canvas, "Jnana phase 18: terminal form" (Permissions boards), and `docs/PHASE19.md`.

Created 13 Dec 2026 (the user asked for one list to test with).

**Setup.** Local PostgreSQL (`postgres` database), table `jnana_tt (id, label, amount)` with rows 1–3. The connection's agent access is Ask before writes; Auto-rollback is left at 5 minutes. "You" means typed at your prompt in the agent's terminal; "Agent" means sent by the QA agent with a name and reason. The agent never clicks a card or a bar: you do.

Reset between runs:

```sql
update jnana_tt set amount = 0 where id in (1, 2); update jnana_tt set amount = 5.50 where id = 3;
```

## A. Yours, Autocommit ticked

| # | Who | Statement | Expect |
|---|---|---|---|
| A1 | You | `select * from jnana_tt order by id;` | ✓ Autocommitted, no side line |
| A2 | You | `update jnana_tt set amount = amount + 1 where id = 1;` | ✓ Autocommitted, ochre side line, no Commit bar |
| A3 | You | `select * from no_such_table;` | × Failed (red), error under the query |

## B. Yours, Autocommit unticked (Confirm commits)

| # | Who | Statement | Expect |
|---|---|---|---|
| B1 | You | untick Autocommit | No "Reconnect to apply" banner |
| B2 | You | `update jnana_tt set amount = amount + 1 where id = 1;` | ○ Uncommitted (ochre). No Commit bar, no buttons: the prompt margin shows `txn 1` and "1 write · 1 row" under it (canvas P1, TX1) |
| B3 | You | `select amount from jnana_tt where id = 1;` | ○ In transaction, the side line continues over the read |
| B4 | You | type `commit;` | ✓ Committed on the write, the read and COMMIT; the side line spans all three; the margin's tag and counts go |
| B5 | You | `update jnana_tt set amount = amount + 1 where id = 2;` then type `rollback;` | One block: `ROLLBACK;  -- typed by you · time` joins the write; ↺ Rolled back (rose), faded |
| B6 | You | `begin;` `select 1;` `rollback;` | The rose side line spans BEGIN to ROLLBACK; no margin state on the reads beyond In transaction |
| B7 | You | `update jnana_tt set amount = amount + 1 where id = 1;` `select * from no_such_table;` | × Failed; the write says Can't commit; the margin shows `aborted` and a red "1 write · can’t commit"; no bar |
| B8 | You | after B7, type `rollback;` | Its own block (the failed read sits between); every block of the transaction Rolled back and faded; the margin clears |
| B9 | You | leave a write open 4+ minutes (Auto-rollback 5 min) | In the last minute a rose "rolls back in 0:42" line under the margin's counts; then Jnana rolls back: `ROLLBACK;  -- rolled back by Jnana · <reason> · time`, faded, joined to the one write; the margin clears |

## C. The agent

| # | Who | Statement (name) | Expect |
|---|---|---|---|
| C1 | Agent | `select * from jnana_tt order by id;` ("Test rows") | Runs at once, no card; name and reason above the query |
| C2 | Agent | `update jnana_tt set amount = amount + 1 where id = 1;` ("Bump row 1"), agent Autocommit on | Ochre Edit card: Deny (red outline) · Always allow · Allow. Allow → one block with `COMMIT;  -- committed by Jnana · Autocommit · time` faded; ✓ Autocommitted; strip says "Autocommit" |
| C3 | Agent | same as C2 ("Bump row 1") | Deny → struck-through block, "Not run" margin, name kept, red "you chose Deny"; the agent hears `declined` |
| C4 | Agent | `delete from jnana_tt where id = 99;` ("Delete nothing") | Red Delete card |
| C5 | Agent | `create table jnana_tt_tmp (id int);` ("Temp table") | Violet Schema change card (Deny it) |
| C6 | Agent | `do $$ begin perform 1; end $$;` ("Do block") | Cyan Code block card, no Always allow |
| C7 | Agent | C2 again, click Always allow | Runs (and, with the agent's Autocommit on, Jnana commits it); the next edit (C2 again) runs with no card, "Always allowed" |
| C8 | Agent | `begin; update jnana_tt set amount = amount + 1 where id = 1;` ("Agent's own transaction") | The transaction stays the agent's: Jnana adds no COMMIT, no bar; the agent ends it with `commit;` (highlighted, `-- sent by Qa19Bot`) |
| C9 | Agent | `set_autocommit { autocommit: false }`, then C2 | Activity step with the reason; strip "Manual commit"; the write stays open (`opened_by: "agent"`, `waits_for_user: false`, `next: "COMMIT"`), no bar; margin `txn 1 · 1 write · 1 row` |
| C10 | Agent | after C9, `commit;` | One block: `commit;  -- sent by Qa19Bot · time`, highlighted; ✓ Committed; answer `{open: false, ended: "committed"}` |
| C11 | Agent | `set_autocommit` while its own transaction is open | Refused with `transaction_open` |

## D. The held write (your transaction open)

| # | Who | Statement | Expect |
|---|---|---|---|
| D1 | You | Autocommit unticked, `update jnana_tt set amount = amount + 1 where id = 2;` | No bar yet (only the margin's tag and counts) |
| D2 | Agent | `update jnana_tt set amount = amount + 1 where id = 3;` ("Bump row 3") | No card. The Commit bar appears (an agent waits): "Qa19Bot is waiting for your Commit or Roll back · Bump row 3", Roll back with its timer, Commit. The agent's paused answer: `waits_for: user_transaction` |
| D3 | Agent | a read while D2 waits | Runs at once, In transaction |
| D4 | You | Commit | Your blocks Committed; then the agent's card comes (Allow or Deny) |
| D5 | Repeat D1–D2, then Roll back | | Your write Rolled back; the agent's card comes |
| D6 | Repeat D1–D2 with Always allow edits on | Commit | The agent's write runs at once after your Commit, no card |
| D7 | Repeat D1–D2, then the agent stops its run | | The Commit bar goes (no agent waits now); nothing of the agent's runs |
| D8 | You | one write open, the agent calls `wait_transaction`; click the bar's Roll back | The bar names the agent (not the client); `ROLLBACK;  -- your Roll back · time` joins the write; the agent hears `rolled_back`, `ended_by: user` |
| D9 | You | as D8, click the bar's Commit | `COMMIT;  -- your Commit · time` joins the write; ✓ Committed; the agent hears `committed` |
| D10 | You | the status bar's "Transaction open" (your transaction, no agent waiting) | Brings the terminal forward, scrolled to its prompt and focused |

## E. Elsewhere

| # | What | Expect |
|---|---|---|
| E1 | The terminal header | No Agent mode switch |
| E2 | The agent's tab title | "Qa19Bot · Terminal N" |
| E3 | Hover a result | The copy split button shows top right; ▾ lists TSV, CSV, Markdown, JSON, SQL INSERT, plain text and Include header row |
| E4 | Production connection | No Autocommit checkbox |

## Results

Record each run below: date, build, and per row ✓, ✗ (with what was seen) or "not run".

### Run 1: 13 Dec 2026, release-local build of d3eef17 (Claude drove the app; the user clicked Always allow)

| # | Result |
|---|---|
| A1–A3 | ✓ |
| B1–B6 | ✓ |
| B7 | ✗ the bar was right (Roll back only, filled), but the earlier write still said Uncommitted, not Can't commit. Fixed in `block_txn` (follows the transaction forward); to re-check |
| B8 | ✓ |
| B9 | ✓ rose in the last minute; "Rolled back automatically · left open 5 minutes · 1 row change undone"; the agent was told (`transaction_lost`) |
| C1 | ✓ |
| C2 | ✓ one block `UPDATE …; COMMIT;` (added by Jnana), Autocommitted |
| C3 | ✓ struck through, name kept; the agent's message said "chose Deny at the real run" (fixed: "on it"; card `allow`) |
| C4–C5 | ✓ red Delete, violet Schema change |
| C6 | ✓ cyan Code block, no Always allow; the agent got `kind: null` (fixed: "code block") |
| C7 | ✓ the next edit ran with no card. The first block's server time was 3.8 s (later 201 ms, before 5 ms): under investigation |
| C8 | ✗ `begin; update …` still asked under Always allow edits (card said Edit, no Always allow); the agent's own `commit;` came back with no blocks and the transaction stayed open (Autocommit was unticked). Open question: should the agent's own transaction get your Commit bar? |
| D1–D2 | ✓ no card, the bar's waiting line; ✗ the line shows the SQL instead of the name "Delete nothing" |
| D3 | ✗ the agent's read was refused: "the Allow card waits for the user", though a held write has no card |
| D4–D5 | ✓ after Commit / Roll back the card comes |
| D6 | ✓ the always-allowed edit ran after Commit with no card; nit: its end says "on your Allow" |
| D7 | ✗ serious: after the agent stopped its run (told "nothing of it ran"), the waiting line stayed and, after Commit, the stopped write's card appeared (Allow would have run it) |
| E1–E2 | ✓ |
| E3 | the copy split button shows on the selected block ✓; the ▾ menu didn't open under background control (check by hand) |
| E4 | not run (no Production connection) |

## Run 2: 13 Dec 2026 (release build with the QA fixes, 0.1.0-alpha.14-phase19, zip sha 44634ac6…)

Only the rows that failed or were fixed in Run 1. Terminal 8, Autocommit unticked, Claude Code always allowed for edits.

| Case | Result |
|---|---|
| B7 | ✓ after the failed read the earlier write says Can't commit; the bar offers Roll back only; after Roll back it says Rolled back |
| C3 | ✓ the agent got "You were asked on the card; the user chose Deny on it. Nothing was written.", `card: "allow"`, `kind: "deletes"` |
| C6 | ✓ same message, `kind: "code block"` |
| C8 | ✓ `begin; update …` ran under Always allow edits with no card; `transaction` said `opened_by: "agent"`, `waits_for_user: false`, `next: "COMMIT"`; the agent's own `commit;` answered with its block and `{open: false, ended: "committed"}`; no Commit bar |
| D2 | ✓ the bar's waiting line says "Qa19Bot is waiting for your Commit or Roll back · Bump row 4" |
| D3 | ✓ a read in the user's open transaction runs at once and says In transaction. A read in the same code run as a held write waits its turn, by design: a run's steps go one at a time (`code/host.rs` `pump`), so it is not refused either |
| D7 | ✓ stopping the run withdrew the held write ("Not run. Cancelled: the agent's code run ended"); after Commit no card came |

## Run 3: 13 Dec 2026 (release build of 0fbf7cf, zip sha 24eb890c…; the full list as updated above)

Claude drove the app and answered the cards (the user's go-ahead: local seeded data). Edits were already always allowed for Claude Code on this connection (since Run 1), so the Edit card couldn't be shown.

| # | Result |
|---|---|
| A1–A3 | ✓ |
| B1–B3 | ✓ no bar; margin `txn 1` and "1 write · 1 row"; the read says In transaction |
| B4 | ✓ write and COMMIT Committed, side line spans all three (the read carries no state word: only writes do, so the list's old wording was wrong) |
| B5 | ✓ one block, `rollback;  -- typed by you · 19:39:24`, Rolled back |
| B6 | ✓ |
| B7 | ✓ Can't commit on the write; margin `aborted`, red "1 write · can’t commit"; no bar |
| B8 | ✓ its own block (the failed read sits between); the transaction's blocks Rolled back |
| B9 | ✓ rose "rolls back in 0:47" under the counts; at 19:38:39 `ROLLBACK;  -- rolled back by Jnana · left open 5 minutes · 19:38:39` joined the write, faded. ✗ the block's output shows only `UPDATE 1`, not the ROLLBACK line (the user's catch; the bar's and typed ends show both) |
| C1 | ✓ |
| C2 | ✓ with edits always allowed (no card): `COMMIT;  -- committed by Jnana · Autocommit · 19:39:57`, faded, Autocommitted |
| C3 | not run as written (no Edit card while edits are always allowed); the Deny path is covered by C5 |
| C4 | ✓ red Delete card, the new foot "Allow runs it. It commits with Autocommit, or when Qa19Bot sends COMMIT."; Allow → Jnana's Autocommit COMMIT, "You chose Allow" |
| C5 | ✓ violet Schema change card; Deny → struck through, "Not run · you chose Deny"; the agent heard `declined`, `kind: "schema changes"` |
| C6 | ✓ cyan Code block card, no Always allow; "Code blocks ask every time" |
| C7 | the second half ✓ (an always-allowed edit runs with no card, C2); the Always allow click not run (a lasting grant, left to the user) |
| C8 | ✓ one block: `begin;` and `commit;` highlighted, `-- sent by Qa19Bot`, Committed |
| C9 | ✓ `set_autocommit` false; strip "Manual commit"; the write stays open, `opened_by: "agent"`, `waits_for_user: false` |
| C10 | ✗ the agent's `commit;` joins (`-- sent by Qa19Bot · 19:42:03`, highlighted) and the answer says committed, but the margin says **Autocommitted**, not Committed (same on D6's block) |
| C11 | ✓ refused, `transaction_open` |
| D1 | ✓ no bar until an agent waits |
| D2 | ✓ the bar appears: "Qa19Bot is waiting for your Commit or Roll back · Bump row 3" |
| D3 | ✓ the agent's read ran at once, In transaction |
| D4/D6 | ✓ after Commit the held write ran at once (edits always allowed), no card; with the agent's Autocommit off it opened the agent's own transaction |
| D5 | ✓ Roll back joined your write (`-- your Roll back`); then the held write ran |
| D7 | ✓ the bar went when the agent stopped; ✗ minor: "Not run. Cancelled: the agent's code run ended" hangs under **your** write's block, reading as if your write didn't run; it should name the agent's held write ("Bump row 3") |
| D8–D9 | ✓ (checked earlier today on this build: the bar names Qa19Bot; Roll back and Commit join as "your Roll back/Commit") |
| D10 | ✗ no "Transaction open" item in the status bar with your transaction open (another tab in front too); the connection tab's Uncommitted badge does nothing on a click. No way in found |
| E1–E2 | ✓ |
| E3 | not run: the ▾ menu doesn't open under background control (check by hand) |
| E4 | not run (no Production connection) |

Re-check of Run 3's four bugs (release build of the fixes on phase19/permissions, zip sha 5767bff8…, Claude drove the app):

| # | Result |
|---|---|
| B9 | ✓ the auto-rollback block's output says `UPDATE 1` then `ROLLBACK` (20:11:28) |
| C10 | ✓ the agent's own `commit;` (Autocommit off) says **Committed** |
| D7 | ✓ "Qa19Bot's “Bump row 3” not run: its code run ended · 20:13" (the first fix said "Claude Code's"; now the registered name) |
| D10 | ✓ "⚠ Transaction open" in the status bar for your transaction in Qa19Bot's terminal; clicked from another tab, it brings that terminal forward |

Seen on the way, not bugs:
- C1's read says Autocommitted (as A1 does): a read outside a transaction under Autocommit.

Seen in Run 2, not bugs:
- A typed statement took the name "Agent's own transaction": Jnana remembers a name per connection and SQL (`names` table), and Run 1 had given that SQL this name.
- The status bar said "Qa19Bot is waiting for your OK" while the write waited for the user's Commit, not a card (nit: could say "for your Commit or Roll back").
- The agent's own `begin; update; commit;` (C8) shows as three blocks; the one-block view (canvas P12–P14) is for the user's own transactions.
