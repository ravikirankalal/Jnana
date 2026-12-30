# Stability: the way to the first full release

Decided by the user on 29 Dec 2026: Jnana is feature complete. No new features unless absolutely necessary. From here the work is testing the whole app end to end on every supported database, making it consistent, smoothing rough edges, and testing speed and hangs, until it is stable.

This file is the plan and the record. A finding goes into the table at the end, with its state.

## Rules of this phase

- A change fixes a defect, an inconsistency, a hang or a slow path. Anything else waits.
- A fix that changes what the user sees or reads is shown first, as before.
- Every fixed defect gets a test at the level where it was seen.
- Every case is judged by four questions: is what Jnana says true, does nothing run twice, is nothing lost without a word, and is it rendered correctly (the last added by the user)?
- The testers may do anything to the databases and servers of their own machines (the user: none of them are theirs).
- All testing agents run on Opus 5.6 (the user).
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

## First use (the user's special focus)

"There are many ways in which a new user could start using the app, and it should seamlessly start and scan existing connections and work, and never, especially never break for a new user." (29 Dec 2026)

A first start is tried in every combination that makes a difference, each in a home folder made for it, with made-up settings of other tools. In every one: the window is there within 2 s, never empty, never stuck, never a crash; what was found is right and said truthfully; there is always one clear next step.

| Part | Cases |
|---|---|
| How it was installed | the zip from a browser, opened from Downloads, moved to Applications, an update from an older alpha, two copies, a folder it can't write to |
| What is on the computer | nothing; each of the tools we read, alone; all together; the same database in several; hundreds of connections; files that are broken, empty, locked, huge, from very old or very new versions, or in another language |
| Where the server is | on this computer (installed, Homebrew, Docker, an app like Postgres.app or DBngin), switched off, another port, a socket only, behind SSH, behind a VPN that's off, in the cloud with TLS only |
| Signing in | no password, saved elsewhere, asked for, wrong, expired, Keychain refused or ignored, a certificate, a user without rights |
| What the person does | connects to what was found, pastes an address (every common form, with typing mistakes), fills in the form, picks a file with SQL, presses Esc, closes the window, quits in the middle of the search, does nothing |
| The first minutes | the first query, the first table, an empty database, a database with 20,000 tables, the first mistake in SQL, the first edit and Commit, where is my result, quit and start again |
| The Mac | light and dark, a small screen, a second screen, full screen, large text, reduced motion, Low Power Mode, VoiceOver, no network, macOS 11 to the newest, questions by macOS (Keychain, network, folders) at a moment when they make sense |

## Data types (a separate effort)

"Each database might offer slightly different data types, and even though sometimes the names are the same, they might offer different functionalities." (the user, 29 Dec 2026)

**No type is forgotten.** The test asks each server for its own list of types and fails for one that has no row in our table. So a new version of a database shows its new types by itself.

**Every type, on every database and version,** with its ordinary value, NULL, the smallest and largest, the empty one, the most precise, and the odd ones (NaN and infinity, year 0 and 9999, BC, the hour that comes twice in autumn, trailing spaces, emoji, a zero byte, nested arrays). Each goes through every way a value takes in Jnana:

| Way | Right means |
|---|---|
| Shown in the grid, in Raw, in the terminal, to an agent | the same text as the database's own client, or it is said what is left out |
| Copied, exported to CSV, JSON and SQL | read back, it is the same value |
| Edited in the grid, undone, and the row found again | the same value is written, and only that row |
| Filtered, sorted, followed as a foreign key | as the server compares |
| In Table details and Edit schema | the type's real name with its length, precision and options; the list of types that fit is right |

**Same name, not the same thing.** Each of these is a case of its own: DATE (Oracle keeps a time), TIMESTAMP (MySQL converts by the time zone, PostgreSQL and Oracle don't), BOOLEAN (a number in MySQL, none in Oracle before 23), an empty text (NULL in Oracle), CHAR and trailing spaces, FLOAT and REAL and their precision, NUMERIC without a precision, JSON (text in MariaDB, its own type in MySQL, two in PostgreSQL), BIT, TIME beyond 24 hours (MySQL), INTERVAL, UUID, ENUM and SET, unsigned numbers, zero dates (MySQL), generated and identity columns.

The result is a table: type × way × database and version. It is written here when the first run is through.

## Areas

Connections and the first page · New connection, TLS, SSH · Database panel and search · Query tabs and files · Completion and formatting · Results: scroll, sort, filter, find, copy, export · Editing rows, commit and roll back · Table details · Foreign keys · Schema map · Edit schema · Terminal · Activity and history · ⌘K · Scripts · Preferences and themes · Agents · Transactions and Production safety · Restore after restart · Updates, reports, quitting

## Stable means

- The whole suite and all live tests pass three times in a row on the release candidate, on every database we name.
- Every area has been driven on every database, with no open defect that loses data, runs something unasked, says something untrue, hangs, or crashes.
- No action keeps the window from answering for more than 100 ms, and every wait can be cancelled or ends by itself.
- The speed numbers of round 4 are written down here, and the release candidate is no slower.
- Every first start in "First use" works, and the program repeats them before each release.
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

29 Dec 2026, on first use, "All as suggested":

8. The Commit bar: "Not committed yet: only you can see this. INSERT changed 1 row in shop." and "Undone in 4:32 unless you commit"; no pid.
9. Nothing found: "No databases found on this computer. Jnana opens databases that are already running. Start one and look again, or paste the address you were given."
10. The search log folds to its one line when the search ends, unless a place couldn't be read.
11. The empty results panel offers "Open table or view…" first. A new Oracle connection starts on TNS alias when aliases were found.

29 Dec 2026, on contact and passwords, "all as suggested":

12. By itself Jnana contacts only databases on this computer; others wait for a click. A connection that was open at quit still reconnects.
13. A found database is signed in to once by itself, read only; never Oracle without a password, and never through a forwarded port.

   Reading taken for 13 (30 Dec 2026). A database in a container on this computer is a database on this computer, when that is sure:
   - Docker or Podman, asked on this computer (which covers Docker Desktop, OrbStack, Colima and Rancher Desktop's `docker`), names a running container of a database image that publishes the port on every address or on loopback: signed in to, whatever process carries the port (`docker-proxy`, `ssh` under Colima).
   - The engine can't be asked (no permission, not answering, not installed, containerd's `nerdctl`): a port held by `docker-proxy`, `vpnkit`, `com.docker.backend`, `gvproxy` or `rootlessport`, or by a process this user can't see, is not signed in to. It may be checked for an answer.
   - A container of a proxy, tunnel or tool image (`socat`, `pgbouncer`, `cloud-sql-proxy`, `mysql-router`, ...): not signed in to. A database image made to forward elsewhere can't be told apart.
   - A container published on a network address only is found at that address, and waits for a click (12).
   - A forwarder (`ssh -L`, `socat`, `kubectl port-forward`, `cloud-sql-proxy`, ...): neither checked nor signed in to. VS Code's and JetBrains' tunnels are processes Jnana doesn't know: the same.
   - A server run directly (`postgres`, `mysqld`, ... seen, or its socket owned by that database's account): signed in to.
   - More than one listener on the port, one at a loopback address and another's on a loopback or on all addresses (`ssh -L` on 127.0.0.1 beside a container on 0.0.0.0): who answers isn't sure, so it waits for a click, whatever the above says. One process alone on several addresses (Colima's and Lima's `ssh`) doesn't count.
14. When the Keychain refuses, new passwords are kept until Jnana quits, never in a file, with Try again.

States below: "in code" means written and read, not yet run; "fixed" means a tester saw it work.

## Findings

| # | Round | Area | Database | What | Weight | State |
|---|---|---|---|---|---|---|
| 1 | 6 | Files | all | Favorites, column pins, preferences, groups, agent sessions, connection links and a few smaller files start empty when they can't be read, and the next save writes over them | loses data | fixed |
| 2 | 6 | Files | all | Groups and links that couldn't be saved are told nowhere in the window | untrue | open, needs words |
| 3 | 2 | New connection | all | Test tunnel is half hidden until you scroll | rough edge | open |
| 4 | 7 | Accessibility | all | Some menu buttons and close buttons have no name or can't be pressed by VoiceOver | rough edge | open |
| 5 | 2 | Quit | all | Quitting with uncommitted changes doesn't offer Commit | rough edge | open |
| 6 | read, 1 | Safety | MySQL, MariaDB | `--` without a space after it was taken for a comment and cut before sending: `DELETE … WHERE v = 2--1` deleted the row with 2, without a question. Confirmed on real servers, in alpha.26 and before | loses data | fixed |
| 7 | read | Queries | MySQL, MariaDB | Every session gets PIPES_AS_CONCAT: `\|\|` means something else than on the server | untrue | fixed |
| 8 | read | Time zones | PostgreSQL, MySQL, MariaDB | Every session is set to UTC, while the form says "Server's" | untrue | fixed |
| 9 | read | Transactions | MySQL, MariaDB | CREATE/DROP TEMPORARY TABLE is told as a commit; ANALYZE and the like commit without being told | untrue | temporary tables were right already; the rest fixed |
| 10 | read | Timeout | MySQL | The statement timeout stops only SELECT | untrue | fixed |
| 11 | read | Sign-in | MySQL 8+ | caching_sha2_password without TLS fails; MariaDB's ed25519 and parsec too | fails | the message says so; signing in that way is open |
| 12 | read | Other | per database | Stale row counts (MySQL 8+), BEGIN ATOMIC split (PostgreSQL 14+), large values cut (Oracle, MySQL, MariaDB), no error position (all but PostgreSQL), cancel told as done (MySQL), escaped quotes in Edit schema (MySQL) | mixed | BEGIN ATOMIC and error position fixed; the others in code |
| 13 | read | Frozen server | all | No time limit on quitting with open edits, COMMIT and ROLLBACK, catalog reads, the steps after sign-in, reconnecting, closing | hangs | fixed; an Oracle user who may not cancel is finding 41 |
| 14 | read | Large results | all | Sort, find and Raw work again over all rows with each arriving part, and on the main thread | slow | in code |
| 15 | read | Terminal | all | Saves copy every block after each statement; blocks and `\watch` grow without limit; ten redraws a second while a statement runs | slow | in code |
| 16 | read | ⌘K and ⌃R | all | History is read from disk while opening and on every key | slow | in code |
| 17 | read | Words and looks | all | 15 inconsistencies in words, icons, hand-drawn states and the shortcut list | rough edge | in code |
| 19 | first use | Contact | all | Found servers on other computers are contacted by themselves, and a forwarded local port counts as this computer; the page promises otherwise | runs unasked | in code (12) |
| 20 | first use | Sign-in | all | A found connection without a password is tried again at every start; an account may lock | runs unasked | in code (13) |
| 21 | first use | Keychain | all | When the Keychain is refused, passwords are kept in a plain file | safety | in code (14) |
| 22 | first use | Search | all | Files in other encodings, in use, huge, more than 500 connections, slow places, sockets, container names: found wrongly or lost without a word | untrue | in code |
| 23 | first use | Addresses | all | Common addresses taken for Oracle or refused | rough edge | in code |
| 24 | first use | First page and form | all | Eight places where a newcomer hesitates or misreads | rough edge | in code |
| 26 | read | Agents | all | Agent steps (`agent_steps.rs`) grow without limit: a cap needs rows identified by something other than their position, which many places, some async, use today | slow | open |
| 27 | types | Edit data | PostgreSQL | Editing a `char(n)` or `bit(n)` column cut the value to one character or bit, and such a key could find another row | wrong data | fixed (alpha.27) |
| 28 | types | Filters and export | PostgreSQL, MySQL | Backslashes doubled or not by a fixed rule instead of the session's setting; `money`, `NaN` and enums with "int" in the name can't be filtered; "is" offered where a type has no `=` | wrong or refused | in code |
| 25 | first use | Start | all | No message when the window can't open; no scratch tab and no reason when the data folder can't be written; ~/Documents read before it's needed | fails | in code |
| 18 | read | Words and keys | all | Six choices: trying again, the results panel, showing rows and schema, looking for databases, stopping a connect, ⇧F10 | rough edge | in code (1 to 6) |
| 29 | types | Edit data | MySQL, MariaDB | Text in a `_bin` collation that looks like `0x41` is taken for bytes: an edit writes `A`, a key finds the row `A` | wrong data | fixed on the branch, not in alpha.27 |
| 30 | types | Results, Edit data | Oracle | `TIMESTAMP(7)` to `(9)` cut to six digits; as a key it could find another row | wrong data | fixed |
| 31 | types | Edit data | MySQL, MariaDB | A `TIMESTAMP` key in the hour that comes twice can mean another row | wrong data | fixed: refused with the reason. A typed value, an exported INSERT or a filter can still mean the other moment |
| 32 | types | Results | all | Bytes over 512 cut with "…" and used as if whole | untrue | in code: whole within 64 MiB a result, else "not shown" |
| 33 | types | Results | all | Long text (text, JSON, XML) has no limit in memory | slow | open: needs a mark per cell that a value isn't whole |
| 34 | read | Safety | all | Writes taken for reads: `WITH … SELECT … INTO`, `EXPLAIN ANALYZE EXECUTE`, `#` in a MySQL name, numbers like `0x1E--`; `RESET MASTER` and `SET GLOBAL` for a read-only agent; a crash on `:année`; a needless question about WHERE | runs unasked | fixed |
| 35 | read | Quit | all | Quitting during a COMMIT said that the changes roll back | untrue | in code |
| 36 | types | Edit data | Oracle | A bound number below 0.1 with an odd count of zeros after its point was stored ten times too large (0.05 as 0.5), and as a key reached another row (a DELETE for 0.0005 removed 0.005). In every version up to alpha.27: 1,181 of 6,511 random numbers wrong | wrong data | fixed: 6,511 of 6,511 byte for byte as python-oracledb |
| 37 | types | Edit data | Oracle | Values over 252 bytes can't be saved from a grid (ORA-01461), a new row waits without an end; BLOBs over 16,383 bytes | fails, hangs | fixed; BLOBs in code |
| 38 | rough | Results, export | MySQL, MariaDB | A row whose first value is 16 MiB or more is taken for the end: "0 rows", an empty export, or a hang | untrue, loses data | fixed |
| 39 | rough | Commit | MySQL, MariaDB | A COMMIT stopped midway is rolled back by the server and told as still open; the next Commit says OK and the rows are gone. A stopped ALTER after an UPDATE: the UPDATE is committed | untrue | fixed |
| 40 | rough | Terminal | all | Programs cut at an inner `;` and their pieces sent: `WITH FUNCTION` (Oracle), `BEGIN ATOMIC` (PostgreSQL), columns named `end` (MySQL); a name `begin` hides the question about a missing WHERE | runs unasked | fixed |
| 41 | rough | Stop | Oracle | A user without ALTER SYSTEM can't stop anything; no wait ends | hangs | fixed: the second Stop closes the connection. The driver's own break stays off: it failed its live tests |
| 42 | rough | Export | MySQL, MariaDB, Oracle | INSERT files: BIT as text (5 loads as 53), geometry refused, Oracle dates in the session's format, long CLOBs, `&`, national text, no character set named | wrong data | in code |
| 43 | rough | Safety | Oracle | Read-only doesn't stop `SELECT f()` where `f` commits by itself, nor FOR UPDATE | runs unasked | open, being fixed |
| 44 | rough | Sign-in | Oracle | Expired password, locked account and full session limit arrive as a wrong password | untrue | open, being fixed |
| 45 | rough | Lost connection | all | An import cut off said its rows were loaded; the driver's sentence and link were shown | untrue | fixed |
| 46 | types | Results | Oracle | A time with a named zone can't be shown; an empty LOB is NULL | untrue | in code |
| 47 | speed | Database panel | MariaDB | 20,000 tables take 4.3 s to list | slow | in code: names first, sizes after |
| 48 | rough | Queries | MySQL 8.0, 26.10, MariaDB 13.1 | EXPLAIN's new format, EXPLAIN ANALYZE of a write, the time-limit error's new words | untrue | fixed |
| 49 | rough | Transactions | MySQL | A DDL that fails has already committed the open changes; Jnana shows them as open and Roll back says OK (18 of 21 failing statements, alpha.27 too) | untrue | in code: after an error the server is asked |
| 50 | SSH | Host keys | all | A recorded host showing another type of key, a wildcard record with another key and an `@revoked` key were accepted without a word | safety | in code, with the security review's eight further ways |
| 51 | SSH | Host keys | all | A host never seen before is accepted without a question | safety | open: needs a screen and the user's decision |
| 52 | SSH | Sign-in | all | keyboard-interactive, two steps, certificates, names and jumps from `~/.ssh/config`, IdentityAgent, IPv6 don't work; several untrue reasons | fails | in code; one-time codes and ProxyCommand need a screen |
| 53 | TLS | Connecting | PostgreSQL, MySQL, MariaDB | "Verify CA" panics | crash | in code |
| 54 | SSH | Connecting | Oracle | A listener that redirects (RAC, SCAN) can't be opened | fails | in code, through a tunnel too; no real cluster tried |
| 55 | types | Export | all | SQL files changed by the servers' own clients: line breaks, backslashes, NUL, long lines | wrong data | in code; an empty CLOB is exported as NULL (known limit) |
| 56 | app | Edit data | all | After an unknown COMMIT the cells said "not run"; Oracle's table stayed empty after a freeze | untrue | in code |

## Speed

29 Dec 2026, debug build, a cloud machine of 4 cores, servers on the same machine, median of 3, 20,000 tables. In ms, memory in MB. A release is measured the same way before it is called no slower.

| | PostgreSQL 16 | MySQL 8.4 | MariaDB 11.4 | Oracle Free |
|---|---|---|---|---|
| Start to the first answer | 697 | 725 | 846 | 766 |
| Connect | 306 | 182 | 194 | 417 |
| Tables listed | 398 | 486 | 4253 | 765 |
| First rows | 385 | 388 | 430 | 448 |
| Open a table | 353 | 371 | 390 | 411 |
| 100,000 rows loaded | 445 | 510 | 573 | 782 |
| Find in 100,000 | 247 | 228 | 317 | 502 |
| 1,000,000 rows loaded | 2099 | 2774 | 3035 | 5490 |
| Find in 1,000,000 | 1367 | 1443 | 1680 | 4861 |
| Memory at the end | 485 | 483 | 489 | 490 |

Sorting 1,000,000 rows, measured until the rows are in order: 1317, 1202, 1349 and 1458 ms.
