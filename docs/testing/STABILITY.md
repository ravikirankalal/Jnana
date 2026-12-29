# Stability: the way to the first full release

Decided by the user on 29 Dec 2026: Jnana is feature complete. No new features unless absolutely necessary. From here the work is testing the whole app end to end on every supported database, making it consistent, smoothing rough edges, and testing speed and hangs, until it is stable.

This file is the plan and the record. A finding goes into the table at the end, with its state.

## Rules of this phase

- A change fixes a defect, an inconsistency, a hang or a slow path. Anything else waits.
- A fix that changes what the user sees or reads is shown first, as before.
- Every fixed defect gets a test at the level where it was seen.
- Test data is made up. Only local, throwaway databases and config folders.
- In this phase sub-agents may take and look at screenshots of the test windows (the user, 29 Dec 2026). Sparingly, to save tokens (the user: "in limitation"): only where a test, the window's tree or the log can't answer; at most 5 looked at per task (10 for the design review); at 1x, cut to the part in question; never the same state twice, never "to be sure". None is committed.

## Databases

| Database | Versions | State on 29 Dec 2026 |
|---|---|---|
| PostgreSQL | 16, and the oldest and newest we name | 16 tested |
| MariaDB | 10.11, 11.4 | both tested in part |
| MySQL | 8.0, 8.4, newest | never tested |
| Oracle | Free 23, and an older one if an image can be had | 23 tested |

Which versions we promise is decided from the results.

## How it stays efficient

- **One program drives the app.** The end-to-end steps are written once (`crates/e2e`): they start the real app, use its automation socket and take the database as a parameter. A run on all databases needs nobody watching and gives a table. Driving by hand is only for what the program can't see.
- **Reading and running go on at the same time.** While the tests run, the code is read for hangs, for differences between databases and for inconsistencies. No one waits for a build to look for defects.
- **Findings are collected, then fixed in batches** by area, the gravest first: one build and one test run per batch, not per fix.
- **Only what a batch touches is tested after it.** The whole suite runs at the start of a round and at its end.
- **Linux first, the Mac last.** The Mac is for what Linux can't show, in one sitting per round.
- **The user decides in one go:** questions and boards are gathered and asked once per round, each with a recommendation.

## Order

1. Baseline (round 1), the reading for rounds 3 and 5, the reading for differences between databases, and the program for round 2: all at once.
2. First batch of fixes: whatever loses data, says something untrue, hangs or crashes.
3. Rounds 2, 3 and 4 with the program, on all databases. Second batch of fixes.
4. Rounds 5 and 6. The user's decisions on consistency, together. Third batch.
5. Round 7 on the Mac. Release candidate, the whole suite three times, one week of daily use.

## Rounds

Each round runs on one commit. It ends when its findings are fixed and the failing parts pass again.

1. **Baseline.** The whole test suite, and all live tests on every database, MySQL included.
2. **End to end, per database.** The app is driven through every area below, on each database.
3. **Hangs.** Server stops, slow network, locked tables, a wait at every prompt, sleep and wake, quit during work, huge results, thousands of objects.
4. **Speed.** Start, first rows, scrolling, typing, opening a table, 20,000 objects, 1,000,000 rows, memory after an hour, CPU at rest. The release build, three runs each.
5. **Consistency.** The same thing has the same word, icon, colour, place and key everywhere; every error says what happened and what to do; every empty state helps.
6. **Data safety.** Files that can't be read or written, a full disk, two windows, a crash in the middle of a write, an update from every alpha since 18.
7. **On the Mac.** Everything above that Linux can't show: menus, Keychain, full screen, sleep, VoiceOver, installing and updating.

## Areas

Connections and the first page · New connection, TLS, SSH · Database panel and search · Query tabs and files · Completion and formatting · Results: scroll, sort, filter, find, copy, export · Editing rows, commit and roll back · Table details · Foreign keys · Schema map · Edit schema · Terminal · Activity and history · ⌘K · Scripts · Preferences and themes · Agents · Transactions and Production safety · Restore after restart · Updates, reports, quitting

## Stable means

- The whole suite and all live tests pass three times in a row on the release candidate, on every database we name.
- Every area has been driven on every database, with no open defect that loses data, runs something unasked, says something untrue, hangs, or crashes.
- No action keeps the window from answering for more than 100 ms, and every wait can be cancelled or ends by itself.
- The speed numbers of round 4 are written down here, and the release candidate is no slower.
- One week of the user's own daily use without a new serious defect.

## Decided by the user

29 Dec 2026, "all as suggested":

1. Trying something again is "Try again" everywhere (not Retry, Look again).
2. The panel under the editor is the "results panel" everywhere.
3. "Show rows" and "Show schema" everywhere (not Preview rows, Open rows, Open schema).
4. "Look for databases", then "Look again" everywhere (not Scan, Find on this computer, Finding databases).
5. A small Cancel beside "Connecting to …" in the connection header.
6. ⇧F10 opens the right-click menu everywhere.
7. Sessions keep the server's time zone, unless the connection sets one. Jnana sets none by itself.

## Findings

| # | Round | Area | Database | What | Weight | State |
|---|---|---|---|---|---|---|
| 1 | 6 | Files | all | Favorites, column pins, preferences, groups, agent sessions, connection links and a few smaller files start empty when they can't be read, and the next save writes over them | loses data | open |
| 2 | 6 | Files | all | Groups and links that couldn't be saved are told nowhere in the window | untrue | open |
| 3 | 2 | New connection | all | Test tunnel is half hidden until you scroll | rough edge | open |
| 4 | 7 | Accessibility | all | Some menu buttons and close buttons have no name or can't be pressed by VoiceOver | rough edge | open |
| 5 | 2 | Quit | all | Quitting with uncommitted changes doesn't offer Commit | rough edge | open |
| 6 | read | Safety | MySQL, MariaDB | `--` without a space after it is taken for a comment: `SELECT 1--1; DELETE …` counts as one read | runs unasked | being confirmed |
| 7 | read | Queries | MySQL, MariaDB | Every session gets PIPES_AS_CONCAT: `\|\|` means something else than on the server | untrue | being confirmed |
| 8 | read | Time zones | PostgreSQL, MySQL, MariaDB | Every session is set to UTC, while the form says "Server's" | untrue | being confirmed, needs a decision |
| 9 | read | Transactions | MySQL, MariaDB | CREATE/DROP TEMPORARY TABLE is told as a commit; ANALYZE and the like commit without being told | untrue | being confirmed |
| 10 | read | Timeout | MySQL | The statement timeout stops only SELECT | untrue | being confirmed |
| 11 | read | Sign-in | MySQL 8+ | caching_sha2_password without TLS fails; MariaDB's ed25519 and parsec too | fails | being confirmed |
| 12 | read | Other | per database | Stale row counts (MySQL 8+), BEGIN ATOMIC split (PostgreSQL 14+), large values cut (Oracle, MySQL, MariaDB), no error position (all but PostgreSQL), cancel told as done (MySQL), escaped quotes in Edit schema (MySQL) | mixed | being confirmed |
| 13 | read | Frozen server | all | No time limit on quitting with open edits, COMMIT and ROLLBACK, catalog reads, the steps after sign-in, reconnecting, closing | hangs | being fixed |
| 14 | read | Large results | all | Sort, find and Raw work again over all rows with each arriving part, and on the main thread | slow | open |
| 15 | read | Terminal | all | Saves copy every block after each statement; blocks and `\watch` grow without limit; ten redraws a second while a statement runs | slow | open |
| 16 | read | ⌘K and ⌃R | all | History is read from disk while opening and on every key | slow | open |
| 17 | read | Words and looks | all | 15 inconsistencies in words, icons, hand-drawn states and the shortcut list | rough edge | being fixed |
| 18 | read | Words and keys | all | Six choices: trying again, the results panel, showing rows and schema, looking for databases, stopping a connect, ⇧F10 | rough edge | needs a decision |
