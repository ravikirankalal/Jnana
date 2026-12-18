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
| C2 | Agent | `update jnana_tt set amount = amount + 1 where id = 1;` ("Bump row 1"), agent Autocommit on | Ochre Edit card: Deny (red outline) · Always allow · Allow. Allow → ✓ Autocommitted; strip says "Autocommit". With your Autocommit unticked, Jnana adds `COMMIT;  -- committed by Jnana · Autocommit · time`, faded, in one block; ticked, the session commits by itself, so Jnana sends no COMMIT: the block ends with a faded `-- committed by Autocommit · time` (a comment, no COMMIT keyword), on writes only, yours and the agent's; a read gets no line |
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
| D3 | Agent | a read while D2 waits, sent as a plain `run` (not inside the waiting code run, and not as a second code run, which is refused `busy`) | Runs at once, In transaction. Inside the same code run it waits its turn: a run's steps go one at a time |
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

## Run 4: 13 Dec 2026, phase 19 regression on the phase 20 build (PR #127, release-local, zip sha 7ac978d1…, signed "Jnana Local Dev")

Claude drove the app as Qa20Bot and answered the cards (local seeded data). Edits still always allowed for Claude Code, so C2 and D4 ran with no card. The table now holds rows 1–20.

| # | Result |
|---|---|
| A1–A3 | ✓ (first run with Autocommit still unticked from Run 3, so it also showed B7: Can't commit, margin `aborted`, red "3 writes · can’t commit", no bar; B8's `rollback;` cleared it) |
| B1–B6 | ✓ no banner; Uncommitted with `txn 1` / "1 write · 1 row", no bar; In transaction; `commit;` Committed across write, read and COMMIT; B5 one block `rollback;  -- typed by you · 21:05:45`; B6 rose line BEGIN to ROLLBACK |
| B7–B8 | ✓ (above) |
| B9 | ✓ rose "rolls back in 0:34" under the margin's counts; then `ROLLBACK;  -- rolled back by Jnana · left open 5 minutes · 21:10:57` joined to the write, output `UPDATE 1` / `ROLLBACK`, Rolled back |
| C1, C2 | ✓ C2: faded `COMMIT;  -- committed by Jnana · Autocommit · 21:06:08`, Autocommitted, strip "Autocommit" |
| C3 | not run (no Edit card while edits are always allowed) |
| C4 | ✓ red Delete card; Allow → Jnana's Autocommit COMMIT, "You chose Allow · 21:06" |
| C5 | ✓ violet card; Deny → struck through, "Not run · you chose Deny"; agent heard `declined`, kind `schema changes` |
| C6 | ✓ cyan Code block card, no Always allow, "Code blocks ask every time"; Allow ran it |
| C7 | not run (Always allow is the user's click) |
| C8–C11 | ✓ one block `begin; … commit;` sent by Qa20Bot, Committed; "Manual commit"; the agent's `commit;` joins and says **Committed**; `set_autocommit` refused `transaction_open` |
| D1–D3 | ✓ no bar until the agent waits; bar "Qa20Bot is waiting for your Commit or Roll back · Bump row 3", "Roll back · 4:59", Commit; the agent's read In transaction |
| D4/D6 | ✓ Commit → your write Committed (COMMIT its own block: the agent's read sat between, as B8); the held write ran at once (always allowed) and, with the agent's Autocommit off, opened its own transaction |
| D7 | ✓ the bar went; "Qa20Bot's “Bump row 3” not run: its code run ended · 21:08" |
| D8 | ✓ `ROLLBACK;  -- your Roll back · 21:08:32` joined; agent heard `rolled_back`, `ended_by: user` |
| D9 | ✓ `COMMIT;  -- your Commit · 21:08:41` joined, Committed; agent heard `committed` |
| D10 | ✓ "Transaction open" from Terminal 4 brought Terminal 2 (B9's open write) forward at its prompt |
| E1–E2 | ✓ |
| E3 | not run (the ▾ menu doesn't open under background control) |
| E4 | not run (no Production connection) |

Phase 20 panel, seen during this run (sent to the builder): your own runs in the agent's terminal never show in the panel (P20-5); a held write (D2) shows nowhere in the panel and the header says Active, not Waiting for you, until it runs (P20-5); while a run's step waits for a card it sits outside its run head (P20-4); a COMMIT step repeats the write's name (P20-6). `wait_transaction` does show as waiting (header, Needs you, status bar).

Re-check of P20-4 to P20-6 (builds 3 and 4, zip sha f90aef23…, Claude drove the app):

| # | Result |
|---|---|
| P20-5 | ✓ your typed read shows at once as yours, with a spinner while it runs; a held write gets a row under its run, "Waiting for you", counted in Needs you; header and status bar say waiting |
| P20-4 | ✓ a card step sits in its run, numbered ("2 Delete nothing · Waiting for you" under run c125) |
| P20-6 | ✓ (build 4) your typed `commit;` and the bar's Roll back add no row: the write's row turns Committed / Rolled back in place; the agent's `commit;` (given the write's name on purpose) and `rollback;` read "Commit" and "Roll back" |

Build 5 (zip sha fa55b6f9…): the approved state redesign (phase 18 canvas 1797182027-5f6d, phase 20 canvas 1797181551-8822 and later).

| Check | Result |
|---|---|
| Running | ✓ steel-blue spinner and ticking clock in the block margin, prompt ("running 3.6 s"), tab and status bar; "Still running · ⌃C or Esc cancels" after 1 s; the clock freezes at the end (15.0 s); Stop on the selected running row in the panel |
| ✓✓ | ✓ terminal margin shows the pair plus its word (Autocommitted green ✓✓; your Commit green + blue); the panel shows the pair alone |
| Step strip, indent | ✓ "Run c130 ✓✓ • ×"; steps indented under their run head, other rows flush |
| Waiting | ✓ your held write reads "○ Uncommitted" then "Waiting for you"; the agent's held step and its strip show the two bars; header "Waiting for you"; a delete card's block margin "Waiting for you" |
| P20-7 | ✗ the agent's `commit;` with no transaction open (Jnana's Autocommit had committed it) answered not_run "the transaction waits for the user's Commit or Roll back … wait_transaction": untrue |
| P20-8 | ✗ a running step shows as a flush row with no run head until it ends; then it moves under "Run cNN" |
| Nits | a selected read's strip dot expands to "Ran"; while running the status bar shows both the agent pill and "running 3.6 s" |

Build 6 (zip sha 6c0fc7a2…): the fixes plus the transaction line (phase 18 canvas 1797186149-36ee, TL1–TL14).

| Check | Result |
|---|---|
| P20-7 | ✓ the agent's `commit;` with nothing open: not_run, `nothing_to_commit`, "No transaction is open … nothing to wait for" |
| P20-8 | ✓ a running step sits under "Run c139" while it runs |
| P20-9 | ✓ the agent's `commit;` after two writes joins the last (Bump row 3); your same-entry `update … id = 4; commit;` joins "-- typed by you", both writes Committed |
| Status bar | ✓ one "Qa20Bot · running 5.9 s" |
| Transaction line | ✓ an autocommitted write is dot, line, dot; BEGIN → write → read → write+COMMIT is one line, thick on writes, thin on BEGIN and the read; your open write starts with a hollow ring; the panel draws the same inside the run's indent |
| Open tail | ✗ with your transaction open, the line stops at the block's foot: no tail into the prompt beside "txn 1" |
| Not-run step | ✗ the agent's `nothing_to_commit` commit shows as "9 Commit" with no state |
| P20-10 | ✓ checked by the user on build 7 (14 Dec): a sideways swipe over a wide result (40 rows × 25 columns) scrolls only sideways |

Build 7 (zip sha c03c6bf1…):

| Check | Result |
|---|---|
| Not-run step | ✓ the agent's `commit;` with nothing open reads "⊘ Not run · nothing to commit", with ⊘ in the strip |
| Transaction line | ✓ ring at BEGIN, thin through BEGIN, thick ochre on the uncommitted write |
| Open tail | ✗ still none: the agent's open transaction (txn 1, 1 write) ends at the block's foot; the offscreen shot shows it but the live window doesn't |

Build 8 (phase 20 follow-up on phase20/followup, zip sha e41f05bd…):

| Check | Result |
|---|---|
| Bare marks | ✓ the agent mark is a bare lapis bot in the margin, strip and panel; no box |
| Open tail | ✓ (corrected) present but faint: at full zoom a 1.5 px line at 55 % ochre runs beside "pg 16 … 1 write · 1 row" and fades out (c145). The earlier ✗ on builds 6–8 came from looking at reduced-scale screenshots and from an accessibility check that can't see it (a plain div has no AX role; fixed for the next build by giving the line pieces the Image role). Whether it should be stronger is a design question for the user. |

## Run 5: 15 Dec 2026, debug build of 2e36177 (same code as 0.1.0-alpha.15)

Claude drove the app as Qa21Bot in its own store, 16:20–16:35 IST (A, B, C1, E) and 18:36–18:49 IST (C2–D10, after the screen had locked). `jnana_tt` no longer existed, so each part created it with rows 1–3 in the `postgres` database (psql, outside the app) and dropped it at the end. Development agent access was set to Ask before writes for the run, so the Edit card could show (C3 and C7 ran for the first time).

| # | Result |
|---|---|
| A1–A3 | ✓ |
| B1 | ✓ no banner; strip "Manual commit", status bar "Confirm commits" |
| B2–B6 | ✓ (B5: `ROLLBACK;  -- typed by you · 16:28:05`, output `UPDATE 1` / `ROLLBACK`) |
| B7 | ✓ Can't commit, margin `aborted`, red "1 write · can’t commit", no bar; header "Transaction aborted" |
| B8 | ✓ |
| B9 | ✓ "rolls back in 0:52" at 4 min 8 s; at 16:33:48 `ROLLBACK;  -- rolled back by Jnana · left open 5 minutes · 16:33:48` joined the write, output `UPDATE 1` / `ROLLBACK` |
| C1 | ✓ ran at once, name and reason kept (answer only; the screen had locked) |
| C2 | ✓ ochre Edit card (Deny red outline · Always allow · Allow), name and reason above; Allow → one block, Autocommitted, "You chose Allow · 18:40", strip "Autocommit". ✗ with your Autocommit ticked no end line shows (the session commits by itself, so Jnana sends no COMMIT; unticked, Jnana's COMMIT line shows, D6). The user (15 Dec): a write under Autocommit gets an end line too, writes only; now a comment-only `-- committed by Autocommit · time` |
| C3 | ✓ first time: struck through, "Not run · you chose Deny · 18:40", name kept; the agent heard `declined` with `not_run` |
| C4 | ✓ red Delete card; Allow → `DELETE 0` |
| C5 | ✓ violet Schema change card; Deny → `declined`, no table created |
| C6 | ✓ cyan Code block card, "Code blocks ask every time", no Always allow; Allow ran it |
| C7 | ✓ first time: Always allow ran it ("since 18:42"); the next edit ran with no card (`by: "always_allow"`). Nit: no visible "Always allowed" mark on that block, only in the answer |
| C8 | ✓ no COMMIT added, no bar, margin `txn 1 · 1 write · 1 row`; the agent's `commit;` joins one block (`begin;` and `commit;` `-- sent by Qa21Bot`), Committed, `{open: false, ended: "committed"}` |
| C9 | ✓ "Turned Autocommit off (manual commit)" with its reason; strip "Manual commit"; `opened_by: "agent"`, `waits_for_user: false`, `next: "COMMIT"`, no bar |
| C10 | ✓ one block `update …; commit;  -- sent by Qa21Bot · 18:43:13`, Committed. Nit: the `commit;` isn't highlighted here (it is in C8) |
| C11 | ✓ refused, `transaction_open` |
| D1 | ✓ no bar, Uncommitted, margin `txn 1` |
| D2 | ✓ no card; bar "Qa21Bot is waiting for your Commit or Roll back · Bump row 3", Roll back with its timer, Commit; `waits_for: "user_transaction"`. Nit: the status bar says "waiting for your OK" |
| D3 | by design, as Run 2 found: a second code run is refused (`busy`), and a read in the same run waits its turn behind the held write (it ran right after the write resolved). The row now says so |
| D4 | ✓ `COMMIT;  -- your Commit · 18:44:51` joined; then the agent's Edit card (Deny) |
| D5 | ✓ `ROLLBACK;  -- your Roll back · 18:45:29`, Rolled back; then the card |
| D6 | ✓ with Always allow edits, after Commit the held write ran at once, `COMMIT;  -- committed by Jnana · Autocommit · 18:46:14` |
| D7 | ✓ the bar went; `Qa21Bot's "Bump row 3" not run: its code run ended · 18:46` |
| D8 | ✓ `ROLLBACK;  -- your Roll back · 18:47:11`; the agent heard `rolled_back`, `ended_by: "user"` |
| D9 | ✓ `COMMIT;  -- your Commit · 18:47:36`; `committed`, `ended_by: "user"` |
| D10 | ✓ from Shop's scratch tab, "Transaction open" brings the terminal forward, focused at its prompt. From another connection (phase 21) the status bar has no "Transaction open"; that connection's header says "1 other needs you", and clicking it switches to Shop with the terminal in front |
| E1 | ✓ |
| E2 | ✗ the first agent terminal on a connection reads "Qa21Bot · Terminal" (no number; the second is "Terminal 2"), while Terminal settings and `app_state` say "Terminal 1" |
| E3 | ✓ first time: on hover the copy split button shows; ▾ lists TSV, CSV, Markdown table, JSON, SQL INSERT, Plain text and a checked Include header row. The "Copy format" AX node has no Press action |
| E4 | ✓ Production: no Autocommit checkbox, red "prod" pill in the margin, status bar "Confirm commits" |

Seen in Run 5 (phase 21):
- ✗ With only your own transaction open and no agent waiting, the connection header's line 2 reads "Waiting for you · Qa21Bot" with a pause mark; it clears on COMMIT or ROLLBACK. It reads the same while an agent really waits (D2), during a card (C2) and after the agent stopped (D7), so it can't tell them apart. Another connection's header meanwhile says "1 other needs you".
- ✗ The Agent panel says Qa21Bot "Holds a transaction open: UPDATE, 1 row" when the open transaction is yours (D1, D2, D7, D8, D10); the agent's answers rightly say `opened_by: "user"`. Right only in C8–C9.
- ✗ `open_terminal`'s `agent_mode.message` says the user answered yes to "Claude Code's request"; the dialog and everything else say Qa21Bot.
- Nit: the relay's reason and the run's reason are joined with " · ", so the reason shows twice.

## Run 6: 16 Dec 2026, on-screen check of the Run 5 fixes and board LN (debug build of fix/dialog-focus 4b4dad4)

Claude drove the app as Qa21Bot (and Qa22Bot on a second connection for LN7) in its own store, 13:34–13:55 IST, 2x shots. `jnana_tt` created and dropped outside the app as in Run 5.

| Check | Result |
|---|---|
| Preferences | ✓ with a query tab or a terminal in front: click a field, switch section, type, ⌘↵, ⌘⇧↵: nothing typed or run behind it; Done and Return hand focus back. ✗ once in 13 tries a letter typed right after the section click reached the query editor behind (no run). A click on the dim area closes Preferences, as the kit's dialogs do |
| Type-in time | ✓ `commit;` 0.56 s, one line 1.10 s, 3 lines 1.55 s, 6 lines 2.05 s |
| Autocommit end line | ✓ yours and the agent's writes end with `-- committed by Autocommit · time`, no COMMIT keyword; none on a read or a failed write; write-then-read makes two blocks, the line on the write's; no copy includes it; unticked + agent Autocommit keeps Jnana's real COMMIT line |
| E2 | ✓ "Qa21Bot · Terminal 1"; your own first terminal "Terminal" (numbers are shared per connection) |
| Agent mode message | ✓ names Qa21Bot |
| Reason once | ✓ |
| `commit;` highlight | ✓ C8 and C10 both bold keyword |
| LN2, LN5 | ✓ "Transaction open 0:02 · 1 write", narrow "Txn open 0:03", no pause mark, no agent; click → your terminal at its prompt |
| LN3 | ✓ "Qa21Bot waits for your OK", narrow "Waiting" + bot; status bar matches; click → the waiting step |
| LN4 | ✓ "Qa21Bot waits for your Commit"; status bar "… your Commit or Roll back on Shop"; click → the terminal with the Commit bar |
| LN6 | ✓ "Qa21Bot · Transaction open", narrow "Txn 0:02"; status bar "Qa21Bot has a transaction open on Shop" |
| LN7 | header ✓ "Waits for your Commit · 1 other"; ✗ the status bar names the other connection's wait, not the front one's |

Seen in Run 6:
- ✗ LN7: with Shop in front (Qa21Bot waiting for Commit) and Orcl waiting too (Qa22Bot, a card), the status bar says "Qa22Bot is waiting for your OK on Orcl"; with Orcl in front it names Shop's wait.
- ✗ After a restart and `resume`, the terminal banner, card, block header and "Reconnected" line name "Claude Code" instead of Qa21Bot (the Agent panel is right). The Commit bar's "Always allow Claude Code's commits" says the program name even before a restart.
- ✗ An agent's write blocked on a row lock held by your open transaction in another session runs ("Still running"), and line 2 stays "Transaction open": nothing says the agent waits on you.
- Nit: the agent's `commit;` with nothing open says "on Autocommit" while the terminal is in manual commit. A restored agent terminal showed its old title "Terminal" and "Claude Code · not connected".

Seen on the way, not bugs:
- C1's read says Autocommitted (as A1 does): a read outside a transaction under Autocommit.

Seen in Run 2, not bugs:
- A typed statement took the name "Agent's own transaction": Jnana remembers a name per connection and SQL (`names` table), and Run 1 had given that SQL this name.
- The status bar said "Qa19Bot is waiting for your OK" while the write waited for the user's Commit, not a card (nit: could say "for your Commit or Roll back").
- The agent's own `begin; update; commit;` (C8) shows as three blocks; the one-block view (canvas P12–P14) is for the user's own transactions.

## Run 7: 16 Dec 2026, on-screen check of phase 21b boards AC, AN, WC, TB, LN4 (debug build of the full build queued 17:07 IST)

Claude drove the app as Qa23Bot (program "Claude Code") in its own store, 17:07–17:24 IST (the on-screen driving then stalled, see below), 2x shots. `jnana_tt` created in the `postgres` database and dropped outside the app; the foreign `jnana_tt` in `shop` was left alone. Maria saw only zero-row writes, rolled back.

| Item | Result |
|---|---|
| 1 Tabs | partial: ✓ query, terminal, table and view tabs open at the end of the strip; ✓ only scratch is pinned (⌘W does not close it); ✓ ⌘W brings the right-hand neighbour forward (left when last). ✗ ⌘⇧T reopens a closed table or view tab at the END of the strip, not "in the place it had, in front" (customers and revenue_by_country, twice). Not tested: drag, "Recently closed" in the tab list |
| 2 Preferences › Agents (940×712) | ✓ "Let agents connect" top right; one table (Agent, Status, Always allow writes + Since, Remove); foot "Add to Claude Code" + Copy command; While agents work; Code runs; no Agent mode column, no Yours, no › |
| 3 Connection dialog | ✓ one Safety page (Read-only, Reconnect, Row limit, Statement timeout, Keep results); no agents, no Confirm commits; saving an edit (also with reconnect) keeps the terminal's Autocommit tick |
| 4 Connects | ✓ first connect: "Allow Qa23Bot to use Jnana?" (Don't allow Esc, Allow ↵); later connect: toast "Qa23Bot connected" bottom right, a click opens the Agent panel |
| 5 Write card in your terminal | ✓ read runs; write card "Claude Code wants to write in Shop", reason, Deny Esc, Allow ↵, ▾ Always allow writes ⌘↵; prompt hidden while waiting; tick on: "Allowed · time", Autocommitted, prompt back; tick off: "Allowed · time", agent-owned open transaction; Deny: "Denied · time", agent told Not run |
| 6 Always allow writes | ✓ from the card: next write on Shop, on Maria and on Maria set to Production ran with no card; switch off in Preferences: card returns (Denied); Read-only (Safety page) refuses the agent ("Not run: Shop is read-only") and your own write in the terminal ("Refused") |
| 7 ask_to_run | ✓ Run box under the prompt, one Run ↵, Esc does nothing; Run: "-- written by Claude Code · run by you · time", no card; no answer: "Not run · no answer", agent told `not_run`/`no_answer`, ↑ brings the statement back |
| 8 No safety question for agents | ✓ agent UPDATE with no WHERE: card only, ran; your own: "Run anyway" / Esc; `jnana.ask_user` is not a function |
| 9 Autocommit end line, LN4 | ✓ "-- committed by Autocommit · time" on a write with the tick on, none with it off; lock wait: "Waits for your open transaction: Commit or Roll back", status bar "Qa23Bot is waiting for your Commit or Roll back on Shop", Commit bar in your terminal with "The agent is waiting for your Commit or Roll back"; Roll back lets the agent's write go |

Seen in Run 7:
- ✗ Item 1: ⌘⇧T puts a reopened table or view tab at the end, not in its old place and in front (shots `r7-01-tabs-f-before.png`, `r7-01-tabs-f-after.png`). Empty query tabs and terminals are not reopened; a discarded modified query comes back as a new "Query N".
- ✗ Naming: card title, block headers, "-- written by", "You chose Always allow … writes" say the program name ("Claude Code"); the sidebar, status bar and Activity say the session name (Qa23Bot); the lock-wait sidebar and Commit bar say "The agent". Boards say {agent}.
- Nit: the lock-wait block's elapsed "34.0 s" is clipped in the narrow margin column.
- Nit: the card's ▾ often needs a second click to open.
- Nit: the Autocommit tick is not shown in a Production terminal (Maria set to Production): the prompt row shows only the time.
- Nit: saving the Edit connection dialog rewrote Shop's `confirm_commits` from true to false (the dialog has no such field now).
- Environment: after the Read-only save at 17:23 the window stopped repainting (screenshots frozen) and clicks by coordinates missed; between 17:24 and 18:31 two stray scripts were created in the QA scripts folder and the sidebar width changed (not by Claude's commands). Removed/restored afterwards.

## Run 8: 16 Dec 2026, on-screen check after the fixes (binary built 18:52 IST, newer than db5932d), Postgres `lab` schema in shop

Claude drove the app as Qa25Bot (program "Claude Code") in its own store, 18:51 to 19:16 IST, 2x shots in `p21/shots8/` (prefix `r8-`). Local DBs only; no tables created; writes were net-neutral updates on `lab.suppliers` (`set rating = rating`), all rolled back; 0 idle-in-transaction sessions at the end. No repaint stop and no stray files this run.

| Item | Result |
|---|---|
| 1 B1 ⌘⇧T | ✓ a closed view tab, table tab and query tab (unsaved text restored) come back in their old place, in front. Nit: a closed terminal is not reopened |
| 2 B2 one name | partial: ✓ card, Run box, blocks, "-- written by Qa25Bot", sidebar, status bar, Activity, lock wait, Commit bar, Release popover all say Qa25Bot. ✗ the Command palette Queries rows say "by Claude Code" (`r8-05-palette-hold-s.png`) |
| 3 ▾ on the write card | ✓ opened with one click, 5 of 5 (`r8-03-caret-s.png`) |
| 4 Lock-wait clock | ✓ on its own line under "Waiting for you", not clipped, counts up (`r8-04-lw-agent2-s.png`, `r8-02-commitbar-s.png`); the elapsed of the waiting statement is recorded correctly (25.5 s and 2 min 59 s) |
| 5 The hold | partial: ✓ run held and went on after close with Preferences, the palette (⌘K), the palette Connections scope (⌘N), the Edit connection dialog, a waiting write card in another terminal, a Run anyway question; ✓ a run already going (`pg_sleep(8)`) finishes with Preferences open, 8.0 s. ✗ the waiting words do not name what is open (sidebar "Waiting for you", status bar "Qa25Bot is waiting for you on Shop"); ✗ with a short `wait_ms` the agent does not hear `needs_user` / `user_deciding`: the call stays pending the whole time the overlay is open (50 s and 90 s tried) and `ask_to_run` ends `not_run` / `no_answer` after close; the chevron connection menu does not hold |
| 6 Autocommit tick after Edit then Save | ✓ the tick stayed as it was (ticked and unticked); ✗ side effect: Save wrote the active terminal's tick into `confirm_commits` (Shop true to false with Terminal 2 ticked), which flipped every Shop terminal, the agent's too, to Autocommit with no notice |
| 7 Run 7 items 2 to 9 on `lab` | ✓ Preferences › Agents layout (Let agents connect, one table, foot, While agents work, Code runs); ✓ Safety page; ✓ write card and Allow/Deny on lab.suppliers; ✓ Read-only refuses the agent and you; ✓ ask_to_run Run / ↑ recall; ✓ own Run anyway question; ✓ sidebar lists `lab` with 10 tables and the view with row counts; ✓ lab.cart_lines grid. Nits: the Agents table has no Since column; the schema chip over lab.cart_lines says "public" |

Seen in Run 8:
- ✗ Palette Queries rows say "by Claude Code" for agent runs (B2).
- ✗ Hold: no wording names the open overlay, and the agent never gets `needs_user` / `user_deciding` with a short `wait_ms` (the call waits until the overlay closes).
- ✗ The pending message to the agent for a card in Terminal 2 says "allow the statement in Qa25Bot · Terminal 1" (wrong terminal named).
- ✗ Edit connection › Save rewrites `confirm_commits` from the active terminal's tick (still from Run 7).
- Nit: `activity_read` shows agent statements with `origin: "you"` (the panel rows show Qa25Bot).
- Nit: a Run box answered by editing the statement (typed over) still shows "-- written by Qa25Bot · run by you"; the agent is told `edited: true`.
- Nit: Esc pressed in an agent terminal during a lock wait cancels the statement (as the hint says).
- Not reproduced: a block showing 40 ms for a 20 to 30 s wait; the lock-wait blocks showed their true elapsed, and a Run box answered after 9 s showed 4 ms because the human wait is not counted.

## Run 9: 16 Dec 2026, on-screen check of the Run 8 leftovers (d31e8be, binary 19:42 IST) and of the terminal spin fix (85bdbb2, binary 20:03 IST)

Claude drove the app as Qa26Bot, then Qa27Bot (program "Claude Code") in its own store, 19:42 to 20:10 IST, 2x shots in `p21/shots9/` (prefix `r9-`). Local DBs only; no tables created; the writes asked for were net-neutral updates on `lab.suppliers`, and the one write card was denied; 0 idle-in-transaction sessions at the end. No repaint stop and no stray files. The first binary hung (item 5); the second answered the same steps in about 100 ms.

| Item | Result |
|---|---|
| 1 The hold | partial: ✓ a run, a write and an `ask_to_run` did not start with Preferences, the Edit connection dialog, the palette, the New tab menu, the tab bar's More menu, the agent's ⋯ menu, the connection chevron menu, a waiting write card in Terminal 2 and a Run anyway question each open; each ran after the overlay closed. ✓ a card in Terminal 2 is named "Terminal 2" to the agent (also in the hold line). ✓ the status bar names what is open ("…close Preferences / the dialog / the palette / the tab bar's More menu / the agent's More menu / the connection menu", "…your OK", "…your answer in Terminal 2"). ✗ the sidebar row says only "Waiting for you" and terminal Line 2 does not change (`r9-01-prefs-s.png`, `r9-01-am-s.png`). ✓ with a top-level `wait_ms: 3000` on the `codemode` call the answer is `needs_user` / `user_deciding` after 3.0 s with `open`, a message and `not_run` (Preferences, a Run anyway question). ✗ `wait_ms` / `wait_s` given inside `jnana.run` or `ask_to_run` is not read by the hold: the call stayed pending 77 s until Preferences closed; `not_run` names the tool `codemode`, not the statement. Not tested: right-click context menus (known gap), the per-tab chevron menu |
| 2 Names | ✓ Palette Queries rows say "R9 dlg by Qa26Bot"; `activity_read` gives `origin: "Qa26Bot"` for the agent's statements (including BEGIN READ ONLY / ROLLBACK) |
| 3 Autocommit | ✓ ticking Terminal 2 left the agent's terminal on manual commit (`list_tabs` autocommit false, Line 2 "Manual commit"); ✓ Edit connection then Save changed nothing (`confirm_commits` stayed as it was; checked with the tick off and on); note: ticking a terminal's Autocommit itself writes `confirm_commits` false for the Shop connection in `connections.json` (unticking writes true again) |
| 4 Table tab path | ✓ "Shop / shop / lab / cart_lines" with no session-schema button, status bar "lab" (`r9-04-cart-s.png`; also warehouses `r9-start-s.png`) |
| 5 Time | first binary (d31e8be) ✗: agent `select * from lab.cart_lines;` (7,000 rows) pegged the app at 100% CPU for more than 8 minutes, no screenshot or `terminal_read` answered, the agent's run stayed "still running" (DB side 30 ms; sampled by the lead: every line of the block re-laid out each frame). Second binary (85bdbb2) ✓: 3 agent runs and 3 runs by hand in the same transcript: block time 95 to 100 ms for the agent, 172 to 248 ms by hand; `took` "23 ms on the server · 68 ms showing the rows" and "23 ms on the server · 157 ms fetching 7,000 rows · 67 ms showing the rows"; the answer reached the agent in about 2 s; typing answered in 54 ms, `terminal_read` in 0.35 s; idle CPU 4 to 5% (`top`), main thread 95% in mach_msg over a 3 s `sample`. ✓ table tab `lab.cart_lines` Limit 100 shows 3 to 6 ms. ✗ a held then released agent run does not show the hold: `took` was "6 ms on the server · 841 ms fetching 1 row" with a 7.3 s hold before it (the statement ran about 6 s after the hold ended in that run, on the first binary). Tooltip text read from `took` (hover not drivable here) |
| 6 Esc in a menu | ✓ with `pg_sleep(20)` and `pg_sleep(30)` running, opening the connection menu and pressing Esc closed the menu only; the statements finished at 20.0 s and 30.0 s |
| 7 Run box edit | ✓ edited then Run (by click) reads "-- written by Qa26Bot · edited and run by you · 20:00:54"; the agent's `wait` answer has `edited: true` and the edited SQL (`r9-07-ran-s.png`) |
| 8 Agents table | ✓ switch on shows "Since 20:02" (`r9-08-since-s.png`); switched off again. "Since 5 Dec"-style date not made (the store holds only today's) |

Seen in Run 9:
- ✗ Hold wording: the sidebar row and terminal Line 2 do not name what is open (the status bar does).
- ✗ Hold: `wait_ms` inside `jnana.run` / `jnana.ask_to_run` code is ignored; only a top-level `codemode` `wait_ms` gives `needs_user`, and `not_run` lists "codemode" rather than the statement.
- ✗ A held run's hold is not in the block's tooltip.
- ✗ (fixed in 85bdbb2) select * of 7,000 rows in a terminal froze the app.
- Nit: a new agent name is refused ("Qa26Bot is another agent session's name") for the session that left 2 min earlier, and its connection is held for 15 min ("frees at 20:20"); Release… in the sidebar frees it.
- Nit: ticking a terminal's Autocommit changes the connection's `confirm_commits` (status bar "Auto-commit"), a connection-level setting rather than a terminal one.
- Nit: after an `ask_to_run` is answered by an edited Run, the block is named "Value" (not the agent's name "R9 box"), `named_by: jnana`.
- Store restored: `connections.json` (Shop true) and `preferences.json` (`always_allow` false, `agent_allow` empty) match the baseline; `sample` needs no `timeout` on this Mac.

## Run 10: 16 Dec 2026, on-screen check of a7bc0b0 (full build 20:21 IST)

Claude drove the app as Qa30Bot (program "Claude Code") in its own store, 20:21 to 20:28 IST, 2x shots in `p21/shots9/` (prefix `r10-`). Local DBs only; no tables created, no writes; 0 idle-in-transaction sessions at the end.

| Item | Result |
|---|---|
| 1 Held words | partial: ✓ the terminal strip says "Qa30Bot is waiting for you to close Preferences." while a run is held and goes back to "Qa30Bot is working in this tab…" after Esc (`r10-01-prefs-s.png`, `r10-01-after-s.png`). ✗ the sidebar Agent header still says "Qa30Bot Working" (no "waiting for you to close Preferences"), and the status bar says "running code on Shop · 1 step" (`r10-01-prefs-s.png`, `r10-02-during-s.png`) |
| 2 In-code `wait_ms` / `wait_s` | partial: ✓ `jnana.run({..., wait_ms:3000})` inside `codemode` with Preferences open answered after 3.1 s with `needs_user` / `user_deciding`, `not_run` = `[{tool:"run", sql, terminal:"t1", code_run:"c158", step:1}]`, steps `not_run: 1`; ✓ `ask_to_run` with `wait_s:3` the same (3.1 s, `tool:"ask_to_run"`). ✗ a held code run is not in the Agent panel while it is held (only after it ends), and the two `needs_user` code runs (c158, c159) never appear there (`r10-03-held-s.png`, `r10-02-panel-s.png`); a code run waiting for the Run box does appear with "Waiting for you" (`r10-05-box-s.png`) |
| 3 Held about 7 s, then released | ✓ block time 7,258 ms, `took` "7.3 s waiting for you to close Preferences · 4 ms on the server"; the answer has `held_ms: 7253`, `held_for: "you to close Preferences"`; the panel shows 7.3 s |
| 4 Clean close | ✓ closing the MCP connection logged "Qa30Bot left (its session ended)" at once; a new session registered the same name Qa30Bot in 1 s and `open_terminal` on Shop took the terminal over (`adopted: true`, `waited_ms: 0`; `r10-04-new-s.png`). Note: after a restart of the app (kill) the earlier session still held Shop until "frees at 20:23", as designed for a dropped connection |
| 5 Run box edit without the "-- jnana:" line | ✓ the box held "-- jnana: R10 box" + SQL; replaced by `select 502 as box_c;`, then Run: block header "R10 box" (named after the agent's name, not "Value"), "-- written by Qa30Bot · edited and run by you"; answer `edited: true`, `name: "R10 box"`, `named_by: "agent"` (`r10-05-ran-s.png`) |
| 6 Big result regression | ✓ `select * from lab.cart_lines;` twice by the agent: answer in 1.6 s and 1.9 s, block 96 to 99 ms, `took` "24 ms on the server · 67 ms showing the rows"; typing answered in 42 to 45 ms; CPU 3 to 4% a few seconds after, 4.7% after 20 s (`top`); `terminal_read` 1.07 s with two big blocks in the transcript (`r10-06-big-s.png`) |

Seen in Run 10:
- ✗ The sidebar Agent header and the status bar do not use the held words (only the terminal strip does).
- ✗ A held code run and the answered-`needs_user` code runs are missing from the Agent panel list.
- Nit: right after the clean close the sidebar header read "Claude Code Active" and the old rows were renamed "Claude Code connected / Took over Qa30Bot · Terminal 1" (`r10-04-left-s.png`); the name comes back after the new session registers.
- Store restored: `connections.json`, `preferences.json` (`always_allow` false, `agent_allow` empty) and the store file list match the baseline; instance pid 15378 and relay 15399/15401 stopped (checked JNANA_CONFIG_DIR), plus the second relay of this run.

## Run 11: 17 Dec 2026, on-screen check of the alpha.16 blank-gap fix (cdeb120, binary 23:45 IST)

Claude drove its own instance (pid 60760) on `fix/terminal-gap` cdeb120, 23:47 to 23:56 IST, 2x shots in `p21/shots11/`. "No blank" was checked by eye on representative shots and by a script that measures the longest run of uniform rows in the transcript (26 to 33 px between blocks is the normal gap; a missing block would show over 100 px). Local DBs only, read-only selects, 0 idle-in-transaction sessions at the end.

| Item | Result |
|---|---|
| 1 22 small queries by hand, 6 more as an agent, at the foot | ✓ after each query the longest blank run was 26 to 33 px (the first two were short transcripts); the transcript was about 40 blocks, far over three windows; last shots `h22-s.png`, `a12-s.png`: last block directly above the input row. The first 6 agent runs (`a1`..`a6`) were taken after the view had been scrolled off the foot by someone touching the window, so they were redone as `a7`..`a12` |
| 2 Top, middle, back to the foot | ✓ no keyboard key scrolls the page (`pageup` is handled but moved nothing), so I used block navigation (⌘↑ x40 to the first block, ⌘↓ x35 back, then Esc): 15 shots `s-up5`..`s-up40`, `s-dn5`..`s-dn35`, `s-end`; blank run 26 px in all; `s-up40-s.png` (top) and `s-end-s.png` (foot) viewed: no blank |
| 3 Window shorter then taller at the foot | ✓ 1440x600, 1440x450, 1440x1000, 1440x700, 1440x901 (`w-short1`, `w-short2`, `w-tall1`, `w-mid`, `w-orig`): longest blank 33 px; the last block always sits right above the input row (`w-short2-s.png`, `w-tall1-s.png` viewed) |
| 4 Big block + 2 small ones | ✓ `select * from lab.cart_lines;` 7,000 rows: 276 ms in the block (36 ms on the server, 168 ms fetching, 71 ms showing); the foot after the big block and after each small one has no blank (`g-big`, `g-small1`, `g-small2-s.png`); ⌘↑/⌘↓ through the big block and its neighbours (`g-sel-*`): no blank (largest 26 px, `g-sel-big-s.png` shows the big block from its top). CPU idle 4.1, 4.0, 4.6, then 3.3 and 1.8%; typing one character answered in 50 ms. Scrolling inside the big grid itself could not be driven (no scroll tool) |
| 5 MariaDB, about 10 queries | ✓ 22 queries in a Maria terminal: no blank above the last block after each (only the empty area above the first blocks while the transcript is short, 665 px down to 41 px by query 7; `m05-s.png`); `m12-s.png` and `m22-s.png` viewed. The `lab` schema is not readable by `jnana@%` on MariaDB (ERROR 1142 "SELECT command denied ... `lab`.`payments`"), so queries 1 to 12 are error blocks; queries 13 to 22 use `shop.orders` and `shop.customers` and return rows |

Seen in Run 11:
- No blank gap in any state tried.
- At about 23:49 to 23:50 the window changed from 1440x901 to 1800x1093, a "Find a tab on Shop" popup was open and the view was off the foot; only my process was on the automation socket, so likely the user touched the window. I noted it, redid the agent part at the foot and continued.
- Nit: the lab tables are not available to the MariaDB test user (grants), so the lab cases the brief asked for cannot run there.
- Nit: a second terminal on another connection is also titled "Terminal 3", so `focus_terminal` by title is ambiguous.
- The app wrote `table-views.json` into the scratch store at launch (restored table tab); removed to match the baseline. `connections.json`, `layout.json` and `preferences.json` (`always_allow` false) unchanged. Instance pid 60760 and relay 60786/60788 stopped.

## Run 12: 18 Dec 2026, on-screen check of fix/agent-truth 9aa58e3 (full build 20:05Z = 01:35 IST), stopped early: the Mac's screen locked at about 01:43:40 IST

Shots in `/private/tmp/claude-501/s/920338199206/scratchpad/p21/shots12/`. The screen was locked from about 01:43:40 (window greyed, no repaint), so every shot after `i9-hang-term1-s.png` is stale and was not used as evidence; app state read through the automation socket and MCP answers after that time are kept, marked "headless". Items 2, 7, 8, 10, 11 and 12 were not reached. Boards AG, CS and Errors were not compared (stopped before that step).

| Item | Result |
|---|---|
| 1 Answers | ✓ one of two steps failing: `completed_with_errors`, `failed: 1`, `message` "1 of 2 steps failed (step 2): ERROR:  column "status" does not exist" (c209); two of two: `failed`, `failed: 2`, "2 of 2 steps failed (step 1 first; see steps.not_done)" (c210); single run: `failed`, "1 of 1 step failed (step 1)" (c211). The Agent panel shows `• ✕` / `✕ ✕` / `✕` per run, each step "Failed"; the pill says "Code run c211 failed · 1 of 1 step failed". ✗ The Activity tab says "Completed" for all three code runs (c209 "2 steps", c210, c211), not completed with errors / failed (`a-item1-activity-s.png`, `a-item1-s.png`) |
| 3 No agent here | ✓ on Dead (never touched by the agent): header "No agent here · Qa32Bot is connected, on Maria", body "An agent's steps on Dead show here. Qa32Bot's steps are on Maria." ⌘⇧A opened the panel (`i3-dead-agent-s.png`). ✗ the agent had terminals on Shop, Maria and Orcl, the text names only Maria. First ⌘⇧A with the window inactive answered `handled: false` |
| 4 open_terminal keeps the front | ✗ default `focus` moved the user's front connection and tab to the agent's new terminal for Maria (twice) and Orcl (three times); it stayed for Shop and for a reused terminal (`i4-before-s.png`, `i4-after-s.png`; app_state `active` read before and after) |
| 5 Typing in the agent's terminal | headless only: the agent's answer for `select pg_sleep(9), 1` (c223) held one block ("R12 slow", `by: agent`). My typed `select 42 as typed_by_user` stayed in the prompt (Enter did not run it while the agent's statement ran, input read back as `'select 42 as typed_by_user\n'`), so "the typed block has no agent name" is not shown. Not conclusive: the screen locked around then |
| 6 Activity credits the name from the first row | partial ✗: the terminal-open rows on Shop (`-- connect PostgreSQL … (terminal 2)`, version, type catalog, search_path) and on Maria were credited "jnana" (seq 29 to 38); only rows after the first `run` (after "reopens with your access") say Qa32Bot. On Orcl the terminal rows were credited Qa32Bot from the first row (`activity_read-item6.json`) |
| 9 Unreachable connect | partial. 10.255.255.1 is a black hole: Jnana's own connect ends "No answer within 5 s" (Can't reach, not 25 s), the agent's `open_terminal` returned `failed` after 5.1 s with that text. With a local listener that accepts and never answers (127.0.0.1:5439, mine, stopped): the terminal says "Hang didn't connect within 25 s" (`i9-hang-term1-s.png`) and `open_terminal` ended at 25.2 s (c219, c222). The agent's `run` on it was refused at once with `not_connected` and "Nothing ran" (c220). ✗ no typed-statement "Nothing was sent" line: a typed `select 1` + Enter while the terminal opened stayed in the prompt (newline in the buffer, no block). ✗ the header and status bar kept "Connecting…" for about 5 s after the terminal said "Can't connect" (connection deadline 30 s, terminal 25 s). ✗ Esc 5 s into the agent's `open_terminal` wait did not free it (call ended at 25 s; headless, possibly not delivered while locked). ✗ a run on a terminal whose first connect had failed (Dead, c218) answered top-level `status: completed`, `steps.done: 1` with the inner `status: "reconnecting"`, `not_run` listed: nothing ran, but the summary reads as a completed step, and c218 has no line in the Agent panel while the pill says "Code run c218 completed" (`i9-agent-dead-s.png`) |

Seen in Run 12:
- ✗ Agent panel: a failed `open_terminal` (c217, c219, c222) shows "Opened Terminal N" without a Failed mark.
- ✗ Agent panel on Orcl grouped the steps of c212 and c216 under the header "Run 12 one of two fails · Run c209" (c209 never touched Orcl) (`i3-pgadmin2-s.png`).
- ✗ The status bar engine part (left) lagged one switch behind after the agent moved the front connection: front Orcl, bar "MariaDB 11.4.14 … shop jnana@%", then "PostgreSQL 16.14 shop public postgres" (`i3-pgadmin-s.png`, `i3-switcher-s.png`).
- The Welcome line of a reconnecting terminal keeps the red "didn't connect within 25 s" text while it says "Reconnecting…".
- The terminal's own Retry and the header Retry are separate: header Retry restarted only the connection, the terminal stayed "Can't connect".
- Store restored: `connections.json` (scratch connections Dead and Hang removed; names, environments, confirm_commits and read_only match, only `last_used` differs), `preferences.json` (`always_allow` false), `layout.json`; no `table-views.json`; instance pid 10278, relay 10341/10343 (clean STOP) and the listener pid 12830 stopped; no transaction left open (Postgres idle-in-transaction count 0); only the user's 24639, 24641 and 94404 remain.

## Run 12 (continued): 18 Dec 2026, on-screen check of fix/agent-truth HEAD cf28c269 (`owners: full` build 20:39:56Z = 02:09 IST)

Shots in `/private/tmp/claude-501/s/920338199206/scratchpad/p21/shots12b/` (2x, `-s` = 1800 px). The coordinator confirmed the binary is HEAD's. The window was often inactive (traffic lights grey): see defect 1. The run was torn down by a session restart after item 2; items 1 to 12 below were all reached (item 2 and the Esc cases on the live instance, boards compared from the shots against AG, CS and Errors ER7 to ER14 text).

| Item | Result |
|---|---|
| 1 Answers / Activity words | ✓ c225 (1 ok + `select 1/0;`) answered `completed_with_errors`, "1 of 2 steps failed (step 2): ERROR: division by zero"; the strip says "Code run c225 completed with errors · 1 of 2 steps failed" and the Activity tab now says "Completed with errors · 1 of 2 steps failed" in the danger tone (`r12b-agentpanel1`, `r12b-activity1`). c224 (two unterminated statements) `completed_with_errors`, "2 of 3 steps failed" |
| 2 Agent leaves | ✓ clean goodbye: header "Qa32Bot left · Its session ended at 02:34 · 14 steps", steps keep Failed and times, log "Qa32Bot left 02:34:07", no pill, and `register` with the same name worked at once (`r12b-i2-left`). ✓ with a net-neutral own `begin;` + select open: header "Left · frees at 02:49 · … Holds a transaction open: 0 rows", switcher "Qa32Bot · Transaction open 0:12", pill "Qa32Bot left a transaction open on Shop", only Shop held; ⋯ › Release… opens "Release Shop from Qa32Bot? Its Terminal 3 becomes yours … The open transaction stays open, now yours … Qa32Bot is told you released it" (`r12b-i2-tx`, `r12b-i2-menu-crop`, `r12b-i2-release`). After Release I rolled back in that terminal (Postgres idle-in-transaction 0). `resume` after the release answered `released` with `became_users`, `transaction.status still_open, owner user`, "don't commit or roll it back" ✓. Drop (`kill -9` of only the relay child): the log says "Qa32Bot dropped · can resume until 02:50" and `resume {session}` restored the terminal (`r12b-i2-dropped2`, `r12b-i2-resumed2`) ✓. ✗ see defects 6 to 9 |
| 3 / 4 No agent here, step grouping | ✓ "Qa32Bot is connected, on Shop, Maria and Orcl." and the Dead body names the same three; steps of c224 and c225 each sit under their own header and connection (`r12b-noagent`, `r12b-agentpanel1`) |
| 5 Typing mid-run | ✓ with ✗ note: the agent's answer held only its blocks ("sleepy", "second", `by: agent`); my `select 99 as typed_mine;` ran afterwards as "You" with no agent name (`r12b-i5-mid`, `r12b-i5-typed`). ✗ ↵ pressed while the agent's statement ran was dropped without a word (text stayed in the prompt, no line like "Not run: Qa32Bot is running a statement"): a silent Enter |
| 6 First rows credited | ✓ the terminal-open rows on Postgres (13 to 16), Maria (30 to 35) and Orcl (43 to 50) are origin Qa32Bot; only the query-tab connection rows say jnana |
| 7 Lost session | ✓ on a fronted terminal: header "Session lost" red, welcome line red, margin "Session lost" + Reconnect, placeholder "Reconnect to run SQL", switcher "Connected · this terminal: Session lost  Reconnect", status bar "Qa32Bot · Terminal 6: Session lost · just now" + Reconnect (`r12b-i7-term6`, `r12b-i8-idle`). ✗ defect 1 (hidden or inactive window), ✗ defect 2 (agent `run` reconnects), ✗ defect 3 (user's terminal reconnected without a trace) |
| 8 Count | ✓ with another tab front the switcher reads "Connected · 1 session lost  Reconnect" (ochre) and clicking the count fronts the lost terminal (`r12b-i8-count0`) |
| 9 Unreachable connect | ✓ ER14: Esc 16 s into the agent's `open_terminal` on Hang answered the agent at once, `failed`, "Stopped: you pressed Esc before Hang connected. Nothing was sent; Retry opens it again."; header "Can't connect", margin "Can't connect" + Retry, "Retry to run SQL"; panel step "Opened Terminal 1 ✗ Failed · didn't connect: Stopped: you pressed Esc before H…" (`r12b-hang-esc`). ✓ one deadline: without Esc the terminal, the connection and the agent's answer ended together at 30 s ("Couldn't open its connection: The server didn't finish signing in. Nothing came back within 30 s…") (`r12b-hang-deadline`). ✓ ER11: ↵ on `select 1` while not connected keeps the statement and says "Not run: not connected. Retry, then ↵ runs it." (`r12b-hang-enter`). ✓ switcher/header Retry acts on the front terminal: all three said Reconnecting…, ↵ during it ran the statement as "You" (ER13 line is not shown; a typed `;` ran as a block "149 ms" and then the terminal went back to "Can't connect" at the 30 s deadline, nothing sent to a server) (`r12b-retry-1`, `r12b-retry-enter2`, `r12b-retry-end2`). ✗ defects 4 and 5 |
| 10 Link dies mid-statement | ✓ `pg_sleep(60)` + `pg_terminate_backend`: block Failed with "The connection to Shop was lost while the statement ran: it may or may not have run." + "FATAL 57P01 …", run `failed` (c232), then the terminal reconnected itself (new pid) (`r12b-i10-dead`). ✓ Esc on a long statement freed the terminal at once (c230, c231) |
| 11 Disconnect / Connect | ✓ ⌄ › Disconnect… dialog "Disconnect Maria? Its 7 tabs close. Qa32Bot loses the connection." with "Forget these tabs", Cancel, Disconnect; afterwards Maria moved from Connected to Recent and the front went to Orcl; clicking Maria in Recent reconnected at once, 7 tabs back, header, switcher and status bar all Connected / MariaDB 11.4.14 (`r12b-i11-menu`, `r12b-i11-dialog`, `r12b-i11-disc`, `r12b-i11-maria-on`). Not seen: Maria's own "disconnected" header (the front moves away on Disconnect); the states in between were read only through app_state (`idle`, then `connected`). ✗ defect 10 |
| 12 CPU / gap | ✓ about 2 to 8 % CPU (`ps`, 5 samples) and 0 to 7 % (`top`, 4 samples) at idle with a blinking caret; longest blank run in the transcript 26 px (`gap.py`, `r12b-gap`) |
| New words: cancel | ✓ Esc on an agent's running step: c230 `completed_with_cancels`, `cancelled: 1`, message "The user cancelled step 2 (Esc or Cancel); nothing of it ran unless its block says so. Your code went on to its end; see steps.not_done."; the block `cancelled`, `cancelled_by: user`; the strip reads "Code run c230 completed · you stopped 1 step", the panel shows the step "Cancelled" with a ⊘ and no red (`r12b-cancel`). ✓ failure + cancel: c231 `completed_with_errors`, "1 of 2 steps failed (step 1)", steps 1 `failed` and 2 `cancelled`, each marked in the panel (`r12b-fail-cancel`) |
| ER9 / ER14 | ✓ ER14 text as above. ER9: ✓ text "The connection to Shop was lost while the statement ran: it may or may not have run." plus the driver error; the "Session lost" + Reconnect state was shown on a terminal that was idle at the loss; a statement-time loss reconnected itself, so the Reconnecting… flash was not captured |

Defects and board disagreements:
1. ✗ A terminal's loss is noticed late when the window is inactive or the tab is hidden. T6 (hidden) was terminated at 02:21:40: no state in the switcher after 15 s, "Session lost" only after `focus_terminal` at 02:22:13; T7 (hidden) terminated at 02:22:31: the switcher still said "1 session lost" (not 2) at 41 s, and "just now" appeared only on fronting at 02:23:24. An idle fronted terminal (T6, pg 66599 terminated at 02:31): `terminal_read` said connected for 16 s, "Session lost · just now" appeared only on the next repaint. Expected (9aa58e35): noticed from the loss itself with "N min ago". Repro: front a query tab, `select pg_terminate_backend(pid)` of a terminal's backend, watch the switcher.
2. Design conflict: the agent's `run` on a Lost terminal reconnects it and runs (c227 at 02:23:32, answer `completed` + `reconnected {by: "agent", attempts 1}`), visible in plain sight (header "Reconnected by Qa32Bot", panel line), while AGENTS.md line 60 says it answers `not_connected` at once; line 493 says it reconnects first. The code follows 493. Docs need one answer.
3. ✗ Transparency: the agent's reconnect of T6 also reconnected the user's lost Terminal 7 (log `02:23:32.824 [Shop] -- reconnect … T2 -> connected`, `.855 … T4 -> connected`): no "Reconnected" line in its transcript, no panel or Activity line, no Reconnect press by the user.
4. ✗ CS4: after Esc on the agent's `open_terminal` on Hang, the switcher and status bar stayed "Connecting to Hang…" for 19 s (until the connection's own 30 s failure) while the terminal already said "Can't connect". ER14 says the connect it started is cancelled.
5. ✗ CS4: `focus_terminal` (and ⌃⌘1) on a failed terminal starts a new connection attempt (02:26:48 to 02:27:18); the switcher and status bar say "Connecting…" while the terminal header stays "Can't connect" with margin Retry.
6. ✗ After the agent left with a held transaction and the user chose Release, the header reads "Qa32Bot ● Active" (green) until the agent resumes, then "Released at 02:35"; the switcher kept "Qa32Bot · Transaction open 0:47" for a transaction that was already the user's (`r12b-i2-released`).
7. ✗ A terminal the agent left still shows the strip "Qa32Bot reconnected this terminal at 02:23 and is working in it." (Terminal 6, `r12b-i2-left`), while the others say "Qa32Bot · not connected. Its blocks stay here."
8. ✗ The pill "Qa32Bot left a transaction open on Shop" stayed after a drop and after `resume` although no transaction was open (Postgres idle-in-transaction 0, `transaction.open false`; `r12b-i2-dropped2`, `r12b-i2-resumed2`). The header chip of a drop reads "Left · frees at 02:50", not "dropped · can resume until 02:50" (only the log line says dropped).
9. ✗ After a leave with a held transaction the same name is "name_taken" until `resume` (`Qa32Bot left at 02:34 IST and can resume until 02:49 IST`), also after Release; a clean leave without a transaction frees the name at once.
10. ✗ CS4 minor: after the agent lost a connection (Maria disconnect, its terminals became the user's with the strip "Qa32Bot · not connected"), the status bar still read "Qa32Bot · idle on Maria" and the panel header "Qa32Bot Idle".
11. Minor: the switcher lists Dead and Hang under "Connected" although they failed; the agent panel's step line is cut at the panel edge without an ellipsis ("Failed · didn't connect: Stopped: you pressed Esc before H"); while an agent's open is still connecting the terminal margin is blank and the prompt looks live ("Type SQL…"), ER12 shows "Reconnecting…" with "Opening…"; the activity numbering of a new agent terminal (panel "Opened Terminal 8", tab "Terminal 3") differs.
- Store restored: `connections.json` (Dead and Hang removed by Edit; names, environments, confirm_commits and read_only match the baseline), `preferences.json` (`always_allow` false, `agent_allow` empty), `layout.json` (sidebar 381), file list as baseline, no `table-views.json`; instance pid 26091, relays 26216/26219, 31664, 32011/32013, 34473/34475 and the listener pid 26757 stopped (checked JNANA_CONFIG_DIR); no transaction left open (Postgres idle-in-transaction count 0); only the user's 94404 remained running.

## Run 12b: 18 Dec 2026, focused re-check of the Run 12 fixes on the `target/debug/jnana` of 03:29 IST (21:59:45Z), partly done: the Mac's screen was LOCKED the whole time

The screen was locked from the start (`ioreg ... ScreenIsLocked`, checked before and after every step), so nothing was unlocked and nothing was taken to the foreground. A locked screen stops frames in my instance: `screenshot` returns a stale frame (`shots12c/probe.png` still says "Connecting to Shop…" after the connection was up), `ui_read` answers "accessibility tree is empty", `click` cannot find "Allow", so every agent call waits at its permission dialog (the relay's retry gave up). The automation tools that read state (`app_state`, `terminal_read`, `connect`, `new_terminal`), `lsof` and the log still worked. Instance pid 47162 on the scratch store `p21/q2` (checked JNANA_CONFIG_DIR), local docker DBs only.

| Item | Result |
|---|---|
| 1 Defect 1, idle terminal's backend killed, Postgres | ✗ (headless) Terminal 3 on Shop, `pg_terminate_backend(66856)` at 03:32:38: 5+ min later `terminal_read` still `connected:true`, the terminal's socket stays CLOSE_WAIT (`lsof`), no log line. The same kill on the UI session (66853) was noticed within about 1 s ("disconnect: lost while idle" in the log, new backend 66901 at 03:34:58) |
| 1 Defect 1, MariaDB | ✗ (headless) terminal on Maria, `kill 5364` at 03:36:29: socket CLOSE_WAIT, `connected:true` after 25 s, no log line |
| 1 Defect 1, Oracle | ✗ (headless) terminal on Orcl, `alter system kill session '47,46500' immediate` at 03:36:48: socket CLOSE_WAIT, `connected:true` after 25 s |
| 1 "Session lost" header, switcher "1 session lost", "N min ago" from the real loss | not checked: needs rendered frames (screen locked) |
| 2 Defect 3 (agent reconnect of its own terminal, `reconnect {connection}` lines) | not checked: needs the agent's permission dialog (locked) |
| 3 Defect 4 (Esc on an agent's opening terminal) | not checked: needs the UI and an agent |
| 4 Defect 5 (switching to a failed connection does not retry) | not checked: needs the UI |
| 5 Defects 6 to 10 (Release, left terminal strip, Dropped wording and pill, register after Release, status bar after a lost connection) | not checked: needs the agent and the UI |
| 6 Defect 2 (`run_file` on a Lost terminal stays `not_connected`, code mode reconnects then runs) | not checked: needs the agent |
| 7 Nits (switcher "Not connected" group CS16, ellipsis in the agent panel step line) | not checked: needs rendered frames |
| 8 ER13 with `select 1;` typed during Retry, "Connect" vs "Retry" label | not checked: needs rendered frames |

Defect for the fix developer (Defect 1 is not fixed for terminals): the upkeep's socket probe (`session.rs` `start_upkeep`, `link_probe::peer_closed`) catches the user session but not an idle terminal's session, on all three engines. The terminal sockets are CLOSE_WAIT (state 5, so `peer_closed` would be true if it ran) and the log has no "lost while idle" line for them. Likely `run_lock.try_lock()` or the driver's `session.try_lock()` is never won for a terminal session (`console/terminal.rs` line 145 starts the same upkeep), or the terminal's link is not `Connected`. To re-check on-screen with the screen unlocked: kill the idle terminal's backend with its tab hidden and the window inactive, expect "Session lost" and the switcher count within about 1 s.

- Store restored: instance 47162 stopped by pid (checked JNANA_CONFIG_DIR); relay 48288/48290 stopped with STOP; `connections.json` unchanged (Shop, Maria, Orcl, Pg Admin), `preferences.json` unchanged (no `always_allow`, no `agent_allow`), file list as before except the stale `automation.sock` removed; Postgres idle-in-transaction 0 and no `jnana` backends left; only the user's 94404 running.

## Run 12c (defect 1 app propagation): 18 Dec 2026, headless, binary of 03:42 IST (after db-owner's re-fix), screen still LOCKED

Instance pid 50944 on the scratch store `p21/q2` (checked JNANA_CONFIG_DIR), local docker DBs only. Each engine: `connect`, `new_terminal`, idle 4 s, kill that terminal's backend from a second connection, watch the log and `terminal_read`.

| Engine | Kill | db fired ("session N: the server closed its connection; marked lost") | `terminal_read` afterwards |
|---|---|---|---|
| Postgres (terminal pid 67160) | `pg_terminate_backend` at 03:45:32.8 | ✓ 03:45:32.914, within about 0.1 s | still `connected:true` after 30 s |
| MariaDB (terminal pid 5545) | `kill 5545` at 03:46:31.3 to .40 | ✓ 03:46:31.615, about 0.3 s | still `connected:true` |
| Oracle (terminal sid,serial 184,13181) | `alter system kill session` at about 03:46:35 | ✓ 03:46:36.175, within about 1 s (includes the sqlplus start-up) | still `connected:true` |

The db half of defect 1 is fixed on all three engines (the idle terminal's session is marked Lost in well under 1 s). The app half could not be confirmed headless, for two reasons:
1. `terminal_read` and `app_state` cannot show it. `terminal_read.connected` is `t.session().is_some()` (`crates/app/src/automation/tools.rs` lines 253 and 427), which stays true for a lost session; the doc comment on `TerminalTab::link_state` (`crates/terminal/src/tab.rs` line 927) says exactly that ("`session().is_some()` is not connected ... Use this"). `app_state` only has the connection's own status (the UI session, unaffected). So `connected:true` is not evidence of a gap. Suggestion for the shell or terminal owner: add `link_state` (Open, Lost, Reconnecting, Connecting, Failed) and `lost_since_ms` to `terminal_read` so QA can verify headless.
2. The rendered state (header "Session lost", switcher "1 session lost", "N min ago") needs frames, and a locked screen stops them (`screenshot` returned the start-up frame again, `ui_read` empty). To confirm on-screen with the screen unlocked.
- The killed terminal sockets stay CLOSE_WAIT (4 at the end), as db-owner warned; no reconnect or log line followed (nothing was typed).
- Store restored: instance 50944 stopped by pid; file list as before (stale `automation.sock` removed); `connections.json` names unchanged (Shop, Maria, Orcl, Pg Admin); Postgres idle-in-transaction 0 and no `jnana` backends left; only the user's 94404 running.

## Run 12d: 18 Dec 2026, headless end-to-end check of the Run 12 fixes on the `target/debug/jnana` of 04:04 IST, screen still LOCKED

Instance 57449 on the scratch store `p21/q2` (JNANA_CONFIG_DIR checked), local docker DBs only, agent driven through my relay (client name "Qa32Bot client", which the store already listed as allowed, so no dialog and no preference edit), values read with the new `terminal_read` / `app_state` fields. Dead (port 5999, refuses) and Hang (port 5439, a listener that never answers) were added with `add_connection` and removed again.

| Defect | Result | Seen |
|---|---|---|
| 1 idle terminal killed, all engines | ✓ | Postgres (pid 68524, `pg_terminate_backend`), MariaDB (6073, `kill`), Oracle (43,53506, `alter system kill session`): the kill returned at 0.08 to 0.14 s; the first read of `link_state:"lost"`, `connected:false`, `state_words:"Session lost"`, `state_actions:["Reconnect"]` was at 1.10 s, 1.05 s and 1.12 s (reads every 0.3 s), `lost_since_ms` 180, 147, 124 at that first read; later reads count up from it (15,229 ms 15 s on). `app_state`'s terminal tabs carry the same fields. |
| 4 Esc on an agent's open | ✓ | Agent `open_terminal` on Hang, Esc after about 8 s: the answer `status:"stopped"`, `by:"user"`, `cancelled_by:"user"`, message "Stopped: you pressed Esc before Hang connected. Nothing was sent; Retry opens it again."; the code run c236 `completed_with_cancels`, `cancelled:1`, step `ended:"cancelled"`; `terminal_read`: `link_state:"failed"`, `state_words:"Not connected"`, `state_actions:["Retry"]`, `stopped_by_user:true`, connection status `idle` (not "connecting"); `agent_status` `{title "Qa32Bot · not connected", tone idle, chip "Not connected"}`. The Agent page word "stopped" needs a rendered frame. |
| 5 switch to a failed connection | ✓ for Dead | `connect` Dead: `failed` ("Nothing answers on 127.0.0.1:5999 ..."); `ctrl-cmd-5` (switch to Dead) twice: active = Dead, status stays `failed`, no retry; its terminal `link_state:"failed"`, `state_words:"Not answering"`, `state_actions:["Retry"]`. Never-connected Hang (`idle`): switch `ctrl-cmd-4` connects it (`connecting`), as wanted. |
| 7 a left terminal | ✓ model | After the agent's clean goodbye its terminals read `agent_connected:false`; the Shop one (transaction open) `agent_status` `{title "Qa32Bot left a transaction open on Shop", tone left, chip "Left · frees at 04:23"}`, the Hang one `{title "Qa32Bot client left", tone left, chip "Left at 04:08"}`, never "working". The strip text ("... working in it" gone) needs a rendered frame. |
| 8 drop | ✓ | `kill -9` of the relay's `jnana --mcp` child with a transaction open: `agent_status` `{title "Qa32Bot dropped; it can resume until 04:24", tone left, chip "Dropped · can resume until 04:24"}` (header title and chip both say dropped). After `resume`: tone idle, chip "Idle since 04:08", the "left a transaction" title gone; the tx `opened_by agent` survived resume, `rollback;` ended it; idle-in-transaction 0. |
| 9 register after the goodbye | partly | Same name after a goodbye with the transaction held: `name_taken` ("Qa32Bot left at 04:08 IST and can resume until 04:23 IST; call resume with its session token", as designed until Release), `resume` restored both terminals. "After Release" needs the Release popover (frames): not done. |
| 10 not connected, not "idle on {conn}" | ✓ for a failed connection | Hang (failed open): `agent_status` tone idle, chip "Not connected", title "Qa32Bot · not connected". A connection-level Lost could not be made headless (its UI session reconnects at once); with only the agent's terminal lost (Shop), `agent_status` stays "Qa32Bot is active / Code run completed", which is right since the connection is up. The status bar needs a rendered frame. |
| 3 agent reconnect and the user's lost terminal | ✓ (model); the lines need frames | The agent's terminal lost, the user's Terminal 6 lost 3.7 min: a code-mode `run` on the agent's terminal answered `reconnected {status connected, by agent, attempts 1}` and Terminal 6 stayed `lost` (`lost_since_ms` 223,147). `jnana.reconnect {connection:"Shop", why}` then brought back the agent's terminal and the user's Terminals 5 and 6 (all `open`, `lost_since_ms` null). The "Reconnected by Qa32Bot ..." terminal lines and the Activity "also brought back Terminal N" are status lines and Activity rows that no headless tool lists (`activity_read` lists SQL only): not checked. |
| 2 code run on a Lost terminal | ✓ | Code-mode `run` on the lost terminal c239: `reconnected` in the answer, the select ran (step done 1), `-- reconnect ... T3` in the log, origin Qa32Bot. |
| 2 `run_file` on a Lost terminal | not checked | `run_file` decides by the file's connection (`connection_not_connected`), not by a terminal's link, so a lost terminal on a connected connection does not exercise it; it needs a file open on a lost connection. |
| 7 nits (CS16 group, ellipsis) | not checked | needs frames |
| 8 ER13 | not checked | `terminal_send "select 1;"` on the failed Dead terminal sends nothing and keeps the text in the prompt (no block, no error, `terminal_read` `input:"select 1;"`); Retry is a button click (`terminal-retry`), so the Retry-then-↵ path and the "Not run · not connected" line need frames |

New observations (not in the list above):
1. `terminal_read.agent` and the connection `agent_status` use the MCP client's name ("Qa32Bot client") for a goodbye without a transaction ("Qa32Bot client left", title) while everything else says the registered name "Qa32Bot"; after `resume` the same connection reads "Qa32Bot left". One agent name rule.
2. Switching to a connection whose open was stopped by Esc (Hang, `idle`) starts a connect and un-stops the agent's stopped terminal (`link_state` `reconnecting` right after, then `failed`, "Can't connect" at the 30 s deadline; `stopped_by_user` false). The user's Esc stop is overridden by a connection switch; the switch to Dead (failed) correctly did not retry. Decide whether a stopped open should count as "last connect failed" for CS.
3. After the agent's drop and resume the Hang connection (a goodbye earlier, no transaction) still reads "Left at 04:08" while the Shop one reads idle: two states for one resumed agent.

Needs rendered frames (the on-screen pass): "Session lost" header, switcher "1 session lost" and "Not connected" group (CS16), "N min ago"; the "Reconnected by ..." terminal lines and the Activity "also brought back"; the Esc stop wording on the Agent page ("stopped"); the terminal strip after a leave; Release and register-after-Release (defect 9); status bar words (defects 10); the ellipsis on the panel step line; ER13/ER11 lines; "Connect" vs "Retry" label after an Esc (the `state_actions` say "Retry" for the terminal; the switcher and status bar not read).
- Store restored: my relay (clean STOP), the hang listener (57491) and the instance 57449 stopped by pid (JNANA_CONFIG_DIR checked); `connections.json` back to Shop, Maria, Orcl, Pg Admin (Dead and Hang removed with Edit); `preferences.json` never edited (`agent_allow` empty, no client `always_allow`); file list as before; Postgres idle-in-transaction 0 and no `jnana` backends left; only the user's 94404 running.

## Run 12e (on-screen pass, 2x, build 22:53Z, my instance, local DBs only)

Shots in `/private/tmp/claude-501/s/920338199206/scratchpad/p21/shots12e/` (3600x2186).

1. Defect 1 rendered: OK (Postgres Shop T8 and MariaDB Maria T9, backend killed on a hidden tab). `link_state` `lost` within about 2 s of the kill (`lost_since_ms` 1.5 to 1.8 s); header "Session lost" with Reconnect, "Session lost: the server ended this terminal's session..." welcome line, prompt "Reconnect to run SQL", Database panel "Session ended by the server", switcher "Connected · this terminal: Session lost", other tab in front "Connected · 1 session lost", status bar "Session lost · just now" then "1 min ago" counted from the real loss (`d1-maria-lost-header.png`, `d1-switcher-lost.png`, `d1-switcher-1lost.png`, `d1-maria-1min.png`). Oracle not repeated. Caveat: the window was active during the kill (not occluded).
2. CS16: OK with notes (`cs16-b.png`, `cs16-c.png`). `cs16-b.png`: "Connected": Shop, Maria (Staging); hairline separator; "Not connected": Orcl after End session ("Not connected", muted), Dead "Not answering" (amber), Hang "Can't connect" (red); a connection with a lost session (Maria) stays under "Connected". Notes: (a) a refused port reads "Not answering" (amber), only a failed handshake reads "Can't connect" (red): matches the code's error kinds, not a defect, but the board shows one example only; (b) the ⌃⌘ numbers keep the original order (Dead ^⌘4, Hang ^⌘5 below Orcl ^⌘2/Maria ^⌘3), so the visual order is not the number order; (c) a never-connected connection with no tab (Pg Admin) sits under "Recent", not "Not connected" (by design in `header_ui.rs`); (d) window narrow: first tab clipped ("inal"), last title overlapped by the tab-count/list controls.
3. Defect 3 rendered: partly OK. Agent codemode `jnana.reconnect` of Shop revived the user's Terminal 8 and the agent's Terminal 7; both transcripts end with "Reconnected by Qa32Bot 11:46:23 · its reconnect of Shop brought back every lost session there, this one too." (`d3-user-terminal8.png`, `d3-agent-terminal-activity.png`). DEFECT: the Agent panel row "Qa32Bot reconnected Shop" (expanded `d3-activity-row.png`, `d6-chip.png`) shows only "Qa32Bot was told: connected"; the " · also brought back Terminal 8" sub-text recorded in `reconnect.rs` (`Told.sub`) is never rendered because `agent_log.rs detail()` shows `told_sub` only for Failed/Refused and `Who::Jnana` rows. Expected: the row names the user's revived terminal. I could not open a separate bottom Activity panel (⌘J and the Activity icon did nothing visible), so only the Agent panel was checked.
4. Defect 4/ER rendered: OK. Esc with the Hang terminal in front while the agent's `open_terminal` was connecting: relay answer `completed_with_cancels`, `status "stopped"`, `by "user"`, "Stopped: you pressed Esc before Hang connected. Nothing was sent; Retry opens it again.", next "Don't open it again on your own...". Terminal header "Not connected" muted, red welcome line (matches ER14 text; the board's header says "Can't connect" in red while the build shows "Not connected" muted, per the later spec), prompt "Not connected / Retry to run SQL" + Retry (`d4-after-esc-settled.png`). Agent page step reads "Opened Terminal 1 · Cancelled" with a grey slash circle, not red failed: OK ("Cancelled", not the word "stopped"). Esc with a different tab in front did not cancel the connect (needs the connecting connection's terminal in front; unchanged from earlier runs).
   Nit: right after Esc the strip still read "Working · step 1" for a few seconds, then "Not connected"; and the strip sentence kept "Qa32Bot is working in this tab. Watch it here, and type at your prompt too." beside the "Not connected" chip (`d4-after-esc-settled.png`, `d6-chip.png` before the drop): the sentence contradicts the chip.
5. Defect 7 rendered: OK. After the agent's drop/goodbye the Shop Terminal 7 strip reads "Qa32Bot · not connected. Its blocks stay here. Use this terminal as usual; Qa32Bot takes it back if it returns." (`d6-disc2.png`, `d1-maria-hidden.png`), never "working in it". Status bar "Qa32Bot not connected · holds Shop".
6. Defects 6/8/9 rendered: OK. Disconnect: panel header "Qa32Bot ○ Dropped · can resume until 12:04" and the step line "until 12:04 · Its terminals wait for it; release them now if y…" (`d6-disc2.png`). Release popover "Release Shop from Qa32Bot?" with two bullets ("Its Terminal 7 becomes yours. Nothing in it is closed." / "Qa32Bot is told you released it; its next call has to ask for the connection again."), Cancel and a red "Release connection" (`d6-release-popover.png`). After Release the header reads "Qa32Bot Released at 11:49" (not Active), Activity row "You released Shop from Qa32Bot 11:49:47", the strip and chip are gone (`d6-after-release.png`). The relay's next call was told "disconnected: Jnana closed the connection, call again to reconnect". Register after Release: `register` resumed the session with its remaining Hang terminal and the status bar read "Qa32Bot connected" while the Shop-scoped panel header kept "Released at 11:49" (`d6-after-register2-crop.png`); it is per connection (Shop was released, Hang not), but nothing on screen says so: the status bar says "connected" and the panel says "Released". Possible confusion, not a wrong fact.
7. Defect 10 rendered: OK. After Esc/failed connects the status bar reads "Not connected" (Hang), "Can't connect: The server didn't finish signing in. Nothing came back within 30 s. It may be overloaded." with Retry (Hang), "Dead isn't answering · tried at 11:45" with Retry (Dead), "Not connected" with Connect (Orcl after End session); never "idle". Right side: "Qa32Bot · not connected on Hang  Disconnect".
8. ER13: OK. `select 1;` typed on a not-connected Hang terminal (Retry in flight): block "Refused" with "Not run · not connected: couldn't connect to Hang: The server didn't finish signing in. Nothing came back within 30 s. It may be overloaded. Nothing was sent." on a warning surface (`er13-waiting.png`); matches ER13 (the board's shop-dev text).
9. Panel step line truncates with an ellipsis: OK ("...release them now if y…", `d6-disc2.png`).
10. "Connect" vs "Retry": rendered. After an Esc the switcher header and status bar offer "Connect" (connection level) while the terminal prompt offers "Retry" (terminal level), and the switcher menu for a not-connected connection says "Reconnect": three verbs for one recovery. Not wrong (Connect opens the connection, Retry reopens the terminal) but for a failed connect the status bar says "Retry" (Hang, Dead) and after an Esc "Connect": inconsistent for the same "didn't connect" state. Suggest one word on the status bar ("Retry" for a stopped or failed open; "Connect" only for a connection never tried).

Cleanup: relay stopped (clean STOP), hang listener (78415) and instance (77078) stopped by pid after checking JNANA_CONFIG_DIR; `connections.json` back to Shop, Maria, Orcl, Pg Admin (Dead and Hang removed with Edit); `preferences.json` never edited; Postgres idle-in-transaction 0; only the user's 94404 running.

## Run 23 (phase 23 diagnosis: agent file operations, headless; build 12:49, main 32de1608)

The screen was locked (`ScreenIsLocked`), so no frame rendered and `ui_read` returned "the window's accessibility tree is empty": nothing on screen was read. What was read headless: the agent's answers over MCP (codemode), `activity_read` (the Activity view's statement log), `history.db` (`runs`), and the code for the Agent panel rows and the query tab strip. Surfaces 1 and 3 below are therefore "from code, not rendered"; they must be confirmed on screen. Agent "Qa32Bot" (client name reused: a new client name raises an Allow card that cannot be answered while locked), connection Shop (Postgres), file `qa23/orders.sql` (3 statements).

| Op (agent call) | Told (exact keys) | Step | 1 Agent panel row (code) | 2 Activity view (read) | 3 Query tab strip (code) |
|---|---|---|---|---|---|
| open_terminal Shop | `adopted true`, `connected true`, `step 1` (terminal "Qa32Bot · Terminal 4") | 1 | "Opened Terminal 4" | rows `-- connect … (terminal 2)`, `SELECT version()…`, `SELECT t.oid…`, `SELECT current_schema()…`, origin Qa32Bot | terminal strip (not read) |
| run select 1 (terminal) | block 1 `ok`, `step 2`, named "p23 terminal read" | 2 | named row "p23 terminal read" with the SQL | `BEGIN READ ONLY`, `select 1 as one` "1 row", `ROLLBACK`, origin Qa32Bot | - |
| open_file new (path+text) | `created true`, `step 3`, text, 2 queries, `names` "written" | 3 | "Created orders.sql" | no row (no SQL sent) | "Qa32Bot … created this file. You can type in it too; its edits are undone with ⌘Z." step 3 |
| open_file existing | `created false`, `step 4`, no text | 4 | "Opened orders.sql" | no row | "is working in this file with you. Its edits are undone with ⌘Z." step 4 |
| read_file | `yours true`, `changed_since null`, text/queries; NO `step` | none | one folded "Read orders.sql" line without a number (`record.rs`: `AgentSteps::read`) | no row | strip unchanged |
| edit_file (insert, lines 6-5) | `step 5`, `unsaved true`, `saving true`, `added 3`, `naming` "third" | 5 | "Inserted at line 6 of orders.sql" | no row | "is editing this file with you. ⌘Z undoes its edit." step 5, state "Editing a file" |
| save_file | `saved true`, `step 6`, path | 6 | "Saved orders.sql" | no row | "is working in this file with you. Its edits are undone with ⌘Z." step 6 |
| run_file statement 2 | `status done`, `step 7`, `confirmation.answer not_asked`, statement result tsv | 7 | "Ran statement 2 of orders.sql" | `BEGIN READ ONLY`, `select 2 as b` "1 row", `ROLLBACK` (3 rows), origin Qa32Bot | "is running this file. Results and Messages show below." step 7 |
| run_file whole file | `status done`, `step 8`, 3 statements | 8 | "Ran orders.sql" | 3 x (`BEGIN READ ONLY`, statement, `ROLLBACK`) = 9 rows, origin Qa32Bot | same strip, step 8 |
| open_file no path | `handle f2`, `title "Query 12"`, `path null`, `step 9` | 9 | "Opened Query 12" | no row | strip step 9 |
| delete_file (wait_ms 4000, nobody answered) | run `failed`, `status no_answer`, `step 10`, `ended not_run`, `page_step 10` | 10 | "Wants to delete orders.sql" + the card row | no row | "wants to delete this file. Delete or Don't delete." step 10 |
| release_file | `released "orders.sql"`, `opened_by "the user"`; NO `step` (observed in QA Run 23; **changed in phase 23**: the answer now carries `step` and `edits_kept: true`) | none (**changed in phase 23**: a numbered step) | NO row (code: `Hub::release_file` only clears the strip) (**changed in phase 23**: a row "Released {file}", outcome "released") | no row | strip cleared; no "released" line (that line, `released_text`, exists only for the user's Release of the connection) (**changed in phase 23**: the tab says "{registered name} released this file at HH:MM. Its edits stay; undo them with ⌘Z.") |

Facts:
- Step numbers appear for every file op except read_file (and, as observed in Run 23, release_file, which phase 23 changed: it is now a numbered step) (steps 3 to 10 in one run with the terminal's 1 and 2: one counter per connection, shared with the terminal).
- Every file step is recorded with `Entry.file` (`file_tools.rs begin_step`), and `agent_ui.rs` reads it (place label, lines 468-492), so by code the sidebar Agent panel for Shop has a row for each; I could not see it rendered. The sidebar Agent panel is per connection; the query tab has no panel or list of its own: `crates/query/src/tab/agent_ui.rs` is the strip only, and `query_read` returns no agent fields.
- Activity view: only operations that send SQL appear (the two runs); open, read, edit, save, delete, release never do. The Activity row carries no file or tab: `activity_read` rows have seq, connection, origin, sql, result, lane (no file); `history.db` `runs` keeps `source_kind 1` and `source_detail` = the file path for file runs, `source_kind 4` for terminal runs, so the file is recorded there but `activity_read` does not return it.
- Run rows: a terminal run and a file run both send `BEGIN READ ONLY` / statement / `ROLLBACK` per statement; same wording.
- Author of a statement name in `history.db` is not one value: for the whole-file run, statement 1 "first" `named_by user` (its name line came in with open_file's text), statement 2 "second" `named_by Qa32Bot client` (the client name, as for the terminal's "p23 terminal read"), statement 3 "third" `named_by Qa32Bot` (edit_file); while the agent was told `named_by agent` (open_file `names`). All rows: `agent_name Qa32Bot`, `reason Run 23: f7`, `code_run c255`.
- run_file one statement and whole file are both told `status done` with `confirmation.answer not_asked` (a read-only select); the write path (card) not exercised.
- delete_file: with no answer the agent is told run `failed` / step `not_run` / `status no_answer`, though its own step was numbered 10; the Delete/Don't delete answers could not be tried (needs a click).
- No error or warning in `q2.log` during the run.

Not done (locked screen): any pixel check of the sidebar Agent panel rows, the strip, the Activity view, a pending delete card after no_answer, and what the query tab shows to a user looking at it. Cleanup: relay (clean STOP) and instance 4634 stopped by pid (JNANA_CONFIG_DIR checked), my scratch file `qa23/orders.sql` and its folders removed (listed first), `connections.json` unchanged (cmp), Postgres idle-in-transaction 0, only the user's 94404 running.

## Run 24 (uncommitted): phase 23, the query tab, headless pass

Branch `phase-23-query-tab`, code 3f05fa53 (HEAD a7c440bb is docs on top). Binary `target/debug/jnana` is current: no `.rs` under `crates/` is newer than it, `.build/done/full` ok. Driven only through the automation socket (a11y reads and presses, no screenshots) and an agent relay "Qa32Bot client" on Shop (Postgres, Confirm commits on). History rows 372 onward in my scratch `history.db`.

- Case 1 (one author per run): PASS. whole-file run_file: name sent by the agent `named_by Qa32Bot`, name Jnana filled `jnana`; open_file text then run_file with no names: all `jnana`; `name:["Sent one","","Sent three"]`: Qa32Bot, jnana, Qa32Bot, matching the agent's `named_by`. No `user` and no "... client" in any row of the run.
- Case 2 (code run ends mid-statement): d.sql, `stop {run}` on a run waiting in `pg_sleep(40)`: agent told "You stopped code run c265", `not_run` lists step 2 and "the code after step 2 did not run". Postgres cancelled the statement (`pg_cancel_backend`, 57014, history `ok 0`), panel: statement 1 done, statement 2 failed, statement 3 "Not run". DEFECT: the run head says "Stopped: the agent left" although Qa32Bot was connected and told it stopped the run itself (code says "Stopped by Qa32Bot" only in the Agent panel/other path; `stopped_words` is generic). Whether the statement row names the stopper, and `cancelled_by` in the Activity export, could not be read headless (statement-row text is not in the a11y tree; export is a dialog; `activity_read` has no `cancelled_by`). Ending the run BETWEEN two statements: not reachable (12 x 1 s statements: a stop at the boundary is a race; 150 quick statements finished in under 1 s).
- Case 3a (failure mid-part): e.sql `select 1; select 1/0; select 3; select 4`: agent `not_run` statements 3 and 4 "not sent: an earlier statement failed, so the file run stopped there", messages "Script stopped after statement 2 of 4 / Statements after the error were not sent". Panel: "Not run / It was waiting its turn when the run stopped." for the same two. DEFECT (words differ): the panel row does not say a failure stopped the run.
- Case 3c (wait_ms ending on a slow statement): f.sql `select 1; select pg_sleep(14); select 3; select 4`, `wait_ms:2000`: answer `status running`, statement 2 running, NO `not_run`, statements 3 and 4 not mentioned. By design (one read part: "the part running goes on"), so 3 and 4 ran after the agent was told running (history 389 and 390 `code_run c268`, attributed to a code run the panel already showed "Completed"). Defect candidate: the agent is never told that the rest of the part still runs; PHASE23 expects "Not run". A multi-part wait (needs a write after the slow one) not tried. 3d (no running statement recorded): not reachable.
- Case 3b (held COMMIT under Confirm commits): NOT reached. With autocommit on or off, BEGIN/COMMIT in the file ran as plain statements, no transaction was open, `confirmation not_asked`, so no COMMIT was held. The write card (create temp table) appeared in the agent's terminal tab; Allow's accessible description reads "Allow this, and let Qa32Bot write on every connection without asking...", i.e. the Always-allow tooltip text, a possible mis-attribution in `crates/terminal/src/tab/allow.rs` (`always_copy`). I pressed Allow twice (temp tables only, net neutral; preferences differ only by `last_seen`, no standing permission was recorded).
- Case 4 (both surfaces the same): stop at a confirmation (Deny): agent told `status declined, by user_on_card`, "none of the 3 statements you asked for ran (see not_run)", all three listed with why; the Shop terminal block shows "Cancelled" (the file tab's panel row could not be reached: switching tabs across connections flaked). Connect failure (file on a terminal whose connection has nothing listening): run_file answers only a `refused` error "Nothing answers on 127.0.0.1:5999 ... Connection refused", with no `not_run` list and nothing saying nothing ran, while the panel says "Couldn't connect / Not sent ... Nothing was sent", with statement 2 "Not run". DEFECT (words differ): `run` on the same terminal says "Your run didn't run ... Nothing ran". Also `open_terminal` on that connection returns an ordinary answer (`connected false`, `connection_status failed`, error) while its step is counted failed and the code run `failed`. Refusal by Jnana: not reached (no statement kind refuses on these connections; covered by unit test).
- Case 5 (COMMIT in flight when the session dies): not reached headless (needs a slow COMMIT, i.e. a deferred constraint, and DDL). The db live test is the coordinator's.
- move_file / rename_file: every refusal came back `bad_args` with the reason: already in that folder, name taken in the target, outside the Jnana folder (path /etc/hosts), folder outside the Jnana folder ("../../elsewhere"), name with a slash, rename onto a taken name; `busy` for a running file (move, rename and release); successes: move `step 23` `created_folder true`, rename `step 24`. Not tried: table-tab script, `not_yours` (needs a second agent). release_file now returns `step` (27) with `edits_kept true`; a second release answers `no_file`.
- Doc items 5 and 6 (sidebar Agent panel, editor strip geometry, Scripts drag): left for the on-screen pass.
- Harness: a `click` by label on a non-pressable group returned an error yet a user whole-file run of d.sql started in the same second (read-only; history 382 to 384 `named_by` empty). Escape closed the docked Activity panel and cancelled the running user statement.

On-screen pass, first attempt (approved, after headless): NOT DONE. The Mac screen was locked (`CGSSessionScreenIsLocked` yes, since 16:30:54) when it was to start at 16:48, and stayed locked for the 10 minutes I waited (to 16:59). With the screen locked my instance (new build, 16:38:40, pid 88853, started and stopped by pid) renders no frame: `ui_read` says the tree is empty and a screenshot is a stale frame. Instance stopped, relay stopped, `connections.json` restored (only a last-used timestamp had moved), Postgres idle-in-transaction 0, only the user's Jnana running.

On-screen pass, second attempt (screen unlocked; build 17:34 local, head 0ac584fe): PARTIAL. It ended when a message from the user arrived in my running turn saying "stop this testing." The coordinator did not ask for the stop. Screenshots: `target/shots/q24-*.png` (kept; no more are taken under the new no-screenshots rule).
- Esc rule. Case 1 (panel closed, editor): PASS, one Esc cancels. Cases 2 and 3 (panel opened by itself or by toggle, focus in editor or panel): PASS, Esc1 closes the panel and the statement keeps running, Esc2 cancels. Case 5 (table tab, long query held by a lock from my own psql session, then terminated): PASS both variants. Case 4 (a grid cell focused, panel open): DEVIATION, Esc1 is taken by `ui::Cancel in DataTable` and nothing changes, Esc2 closes the panel, Esc3 cancels. Case 6 (panel open by toggle, focus in panel, agent delete card pending): DEVIATION from "Esc answers the card first", Esc1 is `jnana::CloseDockedPanel in DockedPanel` and closes the panel with the card still pending, Esc2 declines the card; nothing was deleted. Not tried: case 6 with focus in the editor.
- Defect 1 (agent `stop {run}` reads "Stopped by {agent}"): NOT REACHED. The relay child answers a `stop` only after the run it should stop has ended.
- Defect 2 (failure mid-file): agent answer PASS ("not sent: an earlier statement failed, so the file run stopped there"); the panel rows for statements 3 and 4 still read "Not sent: the run was stopped before its turn." (FAIL); statement 1 and the failed statement 2 of an agent file run get no panel rows, only the run head ("Completed with errors").
- Defect 3 (`run_file` on a connection that cannot connect): answer PASS (error code `refused` but with `nothing_sent: true`, a `not_sent` sentence and `not_run` listing statements 1 to 3). Panel shows "Couldn't connect / Not sent", the driver words and "Reconnect and run again", then Statements 2 and 3 "Not run" with the old "stopped before its turn" wording; statement 1 has no row; the row has no connection name and no SQL, unlike the mock.
- Defect 4 (`wait_ms` ending mid-part): answer and head PASS (`queued`, `part_continues`, head "Code finished · statements still running in d6.sql" then "Completed"). The summary row "Statement 1 is still running / The agent stopped waiting for it." was NOT SEEN: the panel for an agent file run shows only its head row.
- Docked panel vs mock: failed user statement truncates its status ("ERROR 42703: colu…") and shows no ERROR/LINE/HINT server lines even when selected; "Stopped by you" wraps to two lines; the NOTICE fold PASSES (3 lines, then "2 more · select the row to see them").
- Not done: `release_file` released line (call failed `no_file`, it needs the handle), Scripts "Move to…" dialog, drag ghost and drop tint, `move_file` on a table tab script, `not_yours` with a second agent.
- Found on the way: my first instance (pid 4999) panicked at about 17:44:43 in gpui-pre-0.3.14 `src/window/a11y.rs:415` ("Duplicate a11y node id", `A11yNodeBuilder::push` during prepaint), after two "focused element has no accessibility node" log lines; two repro attempts did not crash it. The sidebar step "Ran d6.sql" kept a text-less spinner after the run had completed. Clicking `activity-more` by id opened the Connections pool popover instead of a row menu. The table tab ignores `editor_set` and the SQL toolbar edit.

Cleanup: relay stopped (STOP file, pids gone), instance 71245 stopped by pid (JNANA_CONFIG_DIR checked), scratch `qa24*` files and folders and the `Qa24Dead` store folder removed (listed first), `connections.json` restored from the backup (cmp equal), Postgres idle-in-transaction 0, only the user's Jnana running.

On-screen pass, third attempt (run 24d, no screenshots; build 18:30:20 local = head a07afe95, newer than every `.rs` under `crates/`; screen unlocked; my instance pid 30041 on the scratch store, words only: accessibility tree, agent answers, `history.db`, the server):
- 1 The failed row. `select refund_at from orders` on Postgres: the tree under the row has exactly one server line, `ERROR 42703: column "refund_at" does not exist` (id `activity-notice-0-0`); there is no `activity-notice-0-1` or `-2`, so no LINE or HINT line and no fold. FAIL against "ERROR, LINE and HINT". Control: a DO block with five notices shows three `NOTICE:` labels and "2 more · select the row to see them", so the tree does show server lines. `activity_read` and `history.db` carry only the one-line result, so the server's LINE and HINT are not kept anywhere I can read. A failed statement from a script run (`select 1/0`): the same single line `ERROR 22012: division by zero`. NOT REACHED: selecting a row (a click needs a point and the tree has no frames), and a failed step of an agent's code run opened from the run head (the head group "doesn't take a press"). Both are on the user's list.
- 2 The crash. No panic in the log from this instance (the only `panicked` line is the old one at line 12040). With the tree on (`ui_read` run after every step): `select 1 as a, 2 as a` rendered two `ColumnHeader | a` and two `Column menu for a` buttons, no panic. Agent code runs with the panel open (c299 stop, c300 and c301 wait) ended without a panic. NOT REACHED: expanding a code run head to its step rows (needs a pointer click).
- 3 Esc, with `select pg_sleep(30)` and the server checked each time. Panel closed, editor focus: one Esc cancels (sleepers 0, `ERROR 57014`). Panel opened by itself: Esc1 closes it, the statement keeps running (sleepers 1), Esc2 cancels. Panel opened by toggle: the same. Grid cell clicked first (script `select 1; select pg_sleep(30)`, focus `Grid|Query results`): THREE presses, Esc1 is handled by the grid and nothing changes, Esc2 closes the panel, Esc3 cancels: same deviation as before. Table tab (lock held on lab.suppliers from my own psql session, then terminated; waiters read from `pg_stat_activity`): panel opened by toggle, Esc1 closes it and the wait goes on (waiters 1), Esc2 cancels (waiters 0). The case with an agent delete card was not re-run.
- 4 Reasons on Not run rows. User script `select 1; select 1/0; select 3; select 4`: panel rows for statements 3 and 4 read exactly "Not sent: an earlier statement failed, so the run stopped there." PASS. Dead connection (Qa24Dead, port 5999), agent `run_file`: the answer says "Couldn’t connect to Qa24Dead ... Nothing was sent." and every `not_run` reads "not sent: Jnana couldn't connect, so nothing in this run was sent". The panel has ONE row: "Couldn’t connect to Qa24Dead", the statement `select 1 as one` under it, "Not sent", the driver words, "Reconnect and run again". The text "Not sent: Jnana couldn't connect, so nothing in this run was sent." is not in the panel tree, and statements 2 and 3 have no row.
- 5 Agent `stop {run}`. Reached this time: a codemode call with `wait_s` 4 returned `paused` while step 2 (`run_file` of `pg_sleep(40)`) kept running; a separate `stop {run:"c299"}` then returned `stopped, by: agent`, the server sleeper went 1 to 0, and the run head in the panel reads "Stopped by Qa32Bot · 1 done, the rest not run". PASS. The stop answer's message says "You stopped code run c299", which reads as if the agent were told the user did it.
- 6 `wait_ms` ending mid-part (`select pg_sleep(14); select 2; select 3`, wait 2000): the head reads "Code finished · statements still running in w7.sql" with a "Running" progress indicator in the status bar, then "Completed" when the statements ended, and the indicator is gone. The answer listed statements 2 and 3 as `queued` with `part_continues`. PASS for the head and the indicator. The step spinner in the sidebar Agent panel is not in the tree: no `ProgressIndicator` remained anywhere after the run, which is consistent with a settled spinner but is not proof. The summary row "Statement 1 is still running / The agent stopped waiting for it." is not in the tree.
- 7 Result history is gone. The session that had a `history` line in `session.txt` (a "Results · Value of pg sleep" tab) restored with no such tab (tab kinds: query and terminal only; my scratch store, not the user's). The palette has no result-history command: "history" finds only "Search terminal history", "result" finds nothing. The tree shows no "Ran n statements" and no "Statement x of n". Saving stopped: a new run (history run 620) added no row to `results` (274 before and after) and the 274 old ones stay. `preferences_read` still lists `history.max_total_result_bytes` (524288000): the setting is still read and stored. "Keep results" appears only in code comments and in a label match in the connection dialog's page mapping (`connections/src/dialog/logic.rs:625`). NOT REACHED: the editor menu, the connection dialog and Preferences › History as the user sees them (the menu buttons "don't take a press" and the dialogs expose only "Done" in the tree).
- 8 Not reached before. `release_file` with a handle: the strip line reads "Yours | Qa32Bot released this file at 18:37. Its edits stay; undo them with ⌘Z." PASS against the mock text. `move_file` with `folder:"qa24b"`: status `moved`, the file is on disk at the new path and the folder was created. NOT REACHED: `move_file` on a table tab's script (no path for it), the Scripts "Move to…" dialog and a drag onto a folder. `not_yours`: a second agent (Qa32OtherBot, a second relay) cannot even open a terminal on Shop: `connection_busy`, "Qa32Bot is working on Shop since 18:35 IST", hint "ask the user to release it, or wait". Its `move_file` on the first agent's file by numeric id, from a terminal on Maria, returned the same `connection_busy` too, so `not_yours` itself was not reached.
- Harness notes: a second relay cannot share an agent session ("held by another connected agent"); an agent name must end in Bot; `palette_open` with a query followed by Escape left the query text in the front editor (my scratch file only; I did not look into why).
- For the user's eyes (nothing captured): (a) a failed `select refund_at from orders`: open its row in Activity and check for ERROR, LINE and HINT lines and the fold; (b) select the row (click it) and read what expands; (c) open an agent's code run head in the panel and expand it to its steps; (d) the sidebar Agent panel after a code run that outlasts `wait_ms`: the step row must not keep a spinner; (e) "Stopped by you" in the status column: wrapped or on one line; (f) docked panel at the default height with a failed row, a Not sent row directly above a real run, and an ending on its own line; (g) Preferences › History: only Runs to keep, a usage line and Clear history; (h) the connection dialog: no "Keep results"; (i) the editor menu: no "Show result history"; (j) Scripts "Move to…" dialog, a drag onto a folder (ghost and drop tint).

Cleanup (run 24d): relays dd and ee stopped (STOP files, pids gone), my instance pid 30041 stopped by pid after checking JNANA_CONFIG_DIR, my psql lock session terminated, scratch `qa24`, `qa24b` and `Qa24Dead` store folders removed (listed first), `connections.json` restored (cmp equal), Postgres idle-in-transaction 0, no `debug/jnana` process left.
