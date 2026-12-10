# Phase 12: query names

Every query gets a short name, written as a comment on the line above it:

```sql
-- jnana: Revenue by country this month
select ...
```

The name is made on this computer from the SQL. It appears in every list of queries above the SQL, and search finds queries by it. Design: the Phase 12 canvas (`docs/prototype/phase12/project/*.dc.html`, approved). The boards are normative for layout and copy. This document is the contract between owners.

## Parts and owners

| Part | Owner | What |
|---|---|---|
| 12a | db-owner | `jnana_db::names`: find, parse and write the name comment; make a name from SQL; decide add / update / keep. No UI. |
| 12b | query-owner | Editor: name on run (statement, script, file), the note after a run, Rename query…, Name queries in this file, ⌘E by name, tab title and location row. History: the name with each run, the shared query row, filters by name. Activity: the same row. |
| 12c | explorer-owner | ⌘K: a Named queries group in All. The `!` scope becomes **Queries**: open tabs and files first, then History by day. ⌘Y opens it. Palette actions Rename query… and Name queries in this file. |
| 12d | terminal-owner | Terminal blocks carry names (TerminalRules board). Runs are named in History. ⌃R finds runs by name. |
| 12e | shell-owner | The query row component in `crates/ui`. Preferences › Editor › Query names. MCP `name` is required on every tool that takes SQL. `read_file` and `read_terminal` return names. Agent step headers are query names (AgentActivity board). The Scripts sidebar filter matches names; a query without a name is labelled Query N. |

## Rules (board: Rules)

- **The comment.** It is the one line directly above a statement: `-- jnana: <name>`. It is the same in PostgreSQL, MySQL, MariaDB and Oracle. Names are in sentence case, at most about 48 characters.
- **No comment above, when it runs:** Jnana adds one. Every unnamed query is named when it runs (if Preferences › Name queries when you run them is on).
- **A Jnana name, and the query changed since it was named, when it runs:** Jnana writes a new name from the new SQL. The note says "Renamed: the query changed", with "Was: …". If the query is unchanged, the name is left alone. Typing never renames; only a run does.
- **A Jnana name you changed:** it differs from the last name Jnana wrote there, so it is yours and is kept from now on. "Rename › Let Jnana name it" hands it back.
- **Any other comment directly above:** left alone, with no name. This covers `--` notes, `/* */` blocks, sqlc's `-- name:`, MySQL's `#` and Oracle's `REM`.
- **Undo.** The added or rewritten line is part of the run's edit, so one ⌘Z takes it out. A script's names are one undo step.
- **In .sql files** the name is an ordinary edit, saved when you save. With "In .sql files too" off, files are not named, only query and scratch tabs.
- **Commands are never named:** `\d`, SET, SHOW, BEGIN, COMMIT, ROLLBACK, and terminal settings.
- **"Query N"** is a label in the Scripts tree for a statement without a name, numbered by its place in the file. It is never written into the file.

## 12a contract: `jnana_db::names`

```rust
pub const PREFIX: &str = "-- jnana:";

/// What sits on the line directly above a statement.
pub enum Above {
    Nothing,
    Jnana(String),        // "-- jnana: X" → X
    OtherComment,         // any other comment: never touched
}

/// The comment above the statement starting at byte `stmt_start` in `text`.
pub fn above(text: &str, stmt_start: usize, engine: Engine) -> (Above, Option<Range<usize>> /* the comment line */);

/// A name from the SQL: verb + main table + filter/join/grouping words, sentence case,
/// ≤ 48 chars, no trailing period. None for commands (SET, SHOW, BEGIN, \d, …).
/// Deterministic; local only.
pub fn generate(sql: &str, engine: Engine) -> Option<String>;

pub enum Decision { Add(String), Update { old: String, new: String }, Keep }

/// `last_written`: the name Jnana last wrote at this statement (None if never);
/// `named_sql`: the statement's normalised SQL when it was named.
pub fn decide(above: &Above, sql: &str, last_written: Option<&str>, named_sql: Option<&str>, engine: Engine) -> Decision;

/// The text edit for a decision: insert "-- jnana: X\n" (keeping indentation) or replace the line.
pub fn edit(text: &str, stmt_start: usize, decision: &Decision, engine: Engine) -> Option<(Range<usize>, String)>;
```

Tests use fixtures for each engine and each Rules case. Use the normalisation History already uses for "the same query", so whitespace and keyword case don't count as a change.

## Shared state

- **Who wrote a name.** Kept in History, which is db-owner's (`jnana_db::history`). `history.db` moves to schema 4, migrated in place:
  - each run gains `name`, `named_by` (`NamedBy { Jnana, User, Agent(String) }`) and `name_was`;
  - `QuerySummary` gains `name` and `named_by`;
  - `History::record_name(connection, engine, sql, name, by)` and `name_record(connection, name) -> Option<NameRecord { by, sql, at }>` are keyed by name, because an edited query has new normalised text.
- **How the editor decides.** For `-- jnana: X`, it reads `name_record(conn, X)`. If `by == Jnana`, then `last_written = X` and `named_sql = rec.sql`. Otherwise the name is the user's and is kept.
- **Search.** It matches run names, old and new.
- **Preferences** (`AppPrefs`, shell). These are `names_on_run` (on), `rename_on_change` (on), `names_in_files` (on) and `names_in_terminal` (on).

## UI contracts

- **Query row** (shell, `jnana_ui::QueryRow`, builder: `new(id, sql)` plus setters for `name`, `tag`, `engine`, `place`, `meta`, `time`, `mark` (Read ring / Write dot), `runs` (strip ticks), `selected`, `failed`), used by every list of queries (board RowAnatomy):
  - The name sits on top as a heading, with the compacted SQL under it, never replacing it.
  - A query with no name shows its SQL first, as now.
  - The right side shows where the query lives.
  - Selecting a row shows the SQL in full.
  - Used in: History, Activity, ⌘K, ⌘Y, ⌘E.
- **Note after a run** (query): "Named when you ran it", or "Renamed: the query changed" with "Was: …". Actions: Rename, Undo (⌘Z), Keep the old name. Keep the old name puts the old name back and marks it as yours.
- **Rename query…** opens on the comment. It is reached from the palette, the ⋯ on a statement in ⌘E, and ⌘K on a query. Its menu has Let Jnana name it.
- **Name queries in this file** names every unnamed statement without running it. It is a palette action, with a Preferences button.
- **Tab title.** A query tab with one statement takes its name. A tab you renamed with F2 keeps your title.
- **Agents (MCP).** `name` is required on run, batch, ask_to_run, explain, dry_run, open_file, edit_file and run_file (one per statement). A call without it is refused with the board's hint. A name you set wins: the tool answers "kept the user's name". Another comment stays: the tool answers "kept the existing comment". History shows "by Claude Code" after the name.

## Entry points (board EntryPoints)

No new shortcuts. F2 still renames a tab, ⌘E still lists statements, and ⌘Y (Ctrl+H) opens the `!` scope, now called Queries.

## Tests

Test status (6 Dec 2026, batched run through the build service): all green.

| Suite | Passed |
|---|---|
| db (unit; names fixtures per engine and Rules case, history schema 4) | 455 (1 ignored, as before) |
| live (Postgres, MariaDB, Oracle) | 30 |
| app: lib 167, main 2, `tests/all.rs` 132, `first_run` 1, `start_view` 6, `startup_restore` 1 | 309 |
| connections | 70 (1 manual: the Oracle advice Copy, from Phase 11) |
| query | 164 |
| history | 45 |
| explorer | 39 |
| scripts | 38 |
| terminal | 64 |
| ui | 37 |
| activity | 13 |

Written with the code: the editor's own writes (a name written on run, the save after it, the text a tab opened with) never read as a change from elsewhere, even when a run follows a keystroke at once, on a scratch tab and on a file tab (`crates/query/src/tab/ui_tests.rs`). A cancelled run reads Cancelled on every engine (57014, 1317, ORA-01013).

Screenshots (archived: history only): `docs/archive/screenshots/phase12/`, at 2x, from the last QA round (all items pass). `OwnWrites-*` show the cases that once raised a false "changed on disk" bar.

## Backlog

- **psql `\i` and `@` script statements are not named.** They are commands that read another file; naming the statements inside it is left for later.
- **Terminal name colour.** The boards disagree (TerminalRules: greyed; AgentActivity: regular text). The build follows TerminalRules; a one-line change if the other is wanted.
- **The file-watcher fix lives in the query tab.** Scripts has its own watcher for the tree; one shared "own writes" record for both would be cleaner.
- **Names in other clients' scripts.** DBeaver scripts imported in Phase 11 are named when they first run, not on import.
