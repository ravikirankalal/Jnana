# Terminal standard query set

One fixed set of queries for testing the terminal. QA, owners and reviewers use
it for every terminal change, so that runs compare like with like across phases
and engines. It tests what the terminal shows and how it behaves. The engines'
own correctness is covered by `crates/db/tests/live.rs`.

| File | What | How to run |
|---|---|---|
| `postgres.sql` | Batch cases T01–T17, no input needed | In a terminal on `shop`: `\i tests/terminal/postgres.sql` |
| `postgres-interactive.sql` | Cases I01–I09 that need a person (Esc, Run anyway, Commit / Roll back, closing a tab, resizing) | Type or paste one case at a time |
| `mariadb.sql`, `mariadb-interactive.sql` | The same cases on MariaDB (`source tests/terminal/mariadb.sql`) | As above |
| `oracle.sql`, `oracle-interactive.sql` | The same cases on Oracle (`@tests/terminal/oracle.sql`) | As above |
| `agent.md` | Agent cases A01–A09: codemode scripts, what the user sees, what the agent is told | Send through the agent bridge |

Case numbers are shared across engines, so T07 is "500 rows" on every engine.
A case missing on an engine has no equivalent there, such as T17c on MariaDB,
where division by zero is a warning rather than an error (MariaDB's T13 shows that warning).

## Data and safety

- Databases come from the seeds in `dev/`: Postgres `shop`, MariaDB `shop`,
  Oracle `jnana@FREEPDB1`. The seed tables are only read.
- Writes go only to the scratch table `jnana_tt`. Each file creates it and drops
  it at the end. Run the set on Development connections only.
- The errors in T17 are meant to happen. They come last in each batch file, in
  case a script stops at its first error.
- Every file was checked against the local servers with the engines' own
  clients (psql, mariadb, SQL*Plus) on 12 Dec 2026. The only errors were the
  intended ones, plus two that are Jnana features: T07b's `LIMIT` on Oracle,
  which Jnana rewrites to `FETCH FIRST`, and T12's two statements on one line,
  which Jnana splits and SQL*Plus doesn't.

## Cases and what the terminal should show

### Reads

| Case | Query | Expect |
|---|---|---|
| T01 | 5 rows from customers | Aligned columns, "5 rows", ok mark, time at the right |
| T02 | No rows | Header only, "0 rows", no error tone |
| T03 | `count(*)` | One value |
| T04 | NULL, `''`, accents, CJK, double space | NULL shows a muted `(null)`, `''` is blank, wide characters stay aligned. On Oracle, `''` is NULL |
| T05 | Engine types (jsonb, uuid, numeric, bool, timestamptz, interval, array; enum on MariaDB) | Values readable, numbers right-aligned |
| T06 | Many columns | No soft wrap; the block scrolls sideways (⇧-scroll) |
| T07 | 500 rows | Paged inside its block; the footer keeps the count |
| T07b | `LIMIT … OFFSET` (Oracle) | "Ran as" shows the `FETCH FIRST` rewrite |
| T08 | One 600-character value | Cut, with a way to see the rest |
| T09 | View or aggregate | Ordinary result |
| T10 | Keywords, functions, strings, numbers, comments, quoted identifiers | The `highlight.syntax` palette, the same as the SQL editor. Quoted identifiers stay in ink, not string colour |
| T11 | Multi-line CTE | Continuation lines hang under the first line's text |
| T12 | Two statements on one line | Two blocks, in order |
| T13 | Server notice, warning or DBMS_OUTPUT | Shown in the block, muted |
| T14 | Client commands (`\dt`, `\d`, `\x`, `\timing`; `SHOW`, `\G`, `status`; `DESCRIBE`, `SHOW USER`) | Native listings; settings change the output |

### Writes

| Case | Query | Expect |
|---|---|---|
| T15 | DDL, INSERT, UPDATE, DELETE on `jnana_tt` | The client's native tags: `INSERT 0 3`, `UPDATE 1`, `DELETE 1` on psql; `Query OK, 3 rows affected` on MariaDB; `3 rows created.` on Oracle |
| T16 | DO block, `BEGIN NOT ATOMIC`, PL/SQL block | Runs with no row count, never "Changed 0 rows" |
| T17a–d | Syntax error, missing table, runtime error, constraint violation | Error tone and the server's message. A syntax error's position points into the typed text |

### Interactive

| Case | What to do | Expect |
|---|---|---|
| I01 | Set up `jnana_tt` with 20 rows | — |
| I02 | Run a 30-second sleep, press Esc | Block reads Cancelled and is muted; the prompt returns |
| I03 | `DELETE` with no WHERE | Bar reads "DELETE has no WHERE…" with Run anyway and Cancel. Cancel gives "Not run" and leaves the rows; Run anyway gives "Deleted 20 rows" |
| I04 | Write inside a transaction | Commit bar under the block; the prompt shows the transaction (`shop=*>` on psql). Roll back leaves the data unchanged |
| I05 | Error inside a transaction (Postgres) | Failed-transaction bar, prompt `shop=!>`; statements are refused until ROLLBACK |
| I06 | Close the tab with a transaction open | Jnana asks to Commit, Roll back or Cancel before closing |
| I07 | Enter without a terminator, ↑ ↓, ⌃R | Enter adds a line; history recall and search work |
| I08 | Resize to about 550 px, then rerun I03 and T08 | Bar text wraps, buttons fold under it, the prompt reads "Type SQL", tabs keep their names |
| I09 | New terminal, run T07, scroll up, run T01 | A new terminal starts at the top; new output follows unless you scrolled up to read |

## Using it in QA

- Run the batch file and the interactive cases on each engine, in light and
  dark. Also run I08 at about 550 px.
- Name screenshots by case and engine, for example `T10-pg-dark.png`,
  `I03-maria-light.png` or `A04-pg-dark.png`. Then a phase's shots line up with
  the last phase's.
- Report by case number: "T16 on Oracle shows Changed 0 rows".
- When a phase changes the expected behaviour, update the Expect column here in
  the same branch.
