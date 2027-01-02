# Code ownership and contracts

The lead agent orchestrates: it assigns ownership, defines contracts between
crates, reviews, integrates, commits and pushes. Code owners write the code.

## Rules for owners

1. Edit only the paths you own. Need a change elsewhere? Ask the orchestrator
   (in your report) instead of editing it.
2. Implement the contract below exactly; extend it, don't rename it. If a
   contract is wrong, say so and propose the change.
3. Don't commit or push: the orchestrator does after review.
4. Dependencies: add them to your own crate's `Cargo.toml`. The root
   `Cargo.toml` belongs to the orchestrator.
5. Report: what changed, what's verified (in a running app vs compiled), gaps.

## Owners

| Owner | Paths | Scope |
|---|---|---|
| **db-owner** | `crates/db/**` (incl. `vendor/oracle-rs`), `dev/**` | Engines, sessions, cancel, introspection, activity log, store, formatting, live tests |
| **shell-owner** | `crates/ui/**` (except the design system below), `crates/connections/**`, `crates/app/**`, `crates/scripts/**`, `crates/shots/**`, `crates/codemode/**` (phase 17) | Theme, tokio bridge, actions + keymap, connection manager + dialog, window shell (title bar, sidebar slot, tabs, status bar), ⌘K palette, Preferences, script folders, headless screenshots, the code-mode sandbox |
| **ds-owner** (phase 17; a shell-owner agent of its own) | `crates/ui/src/system/**`, `crates/ui/tests/no_style_overrides.rs` | The design system's components (`docs/PHASE16.md`, `docs/PHASE17.md` "Design system additions") |
| **shell-owner** (mocks harness; from 18 Dec 2026) | `crates/mocks/src/lib.rs`, `crates/mocks/Cargo.toml`, `crates/mocks/tests/**`, the `mocks` feature in `crates/app/**` | The harness the boards run on: the `Board`/`EntryPoint` types, the PNG renderer, the Mocks window |
| **design-owner** (boards; from 18 Dec 2026) | `crates/mocks/src/<phase>*.rs` and their entries in `boards()` | The boards themselves — one per screen a phase changes, built only from `crates/ui/src/system`, rendered to PNG for the user's approval. A board the app must match is the design; see CLAUDE.md "Mockups before product, in Rust". A board that needs a component the library lacks is blocked on shell-owner adding it: ask, never hand-roll a look-alike in the board |
| **query-owner** | `crates/query/**`, `crates/activity/**` (`crates/history/**` was removed in phase 23) | Query tab (editor, run/cancel, results grid; its Activity is docked under the grid), Activity view |
| **explorer-owner** | `crates/explorer/**`, `crates/app/src/palette.rs`, `crates/app/src/palette/**` | Sidebar: connection list + schema tree, filter, preview actions |
| **terminal-owner** | `crates/terminal/**`; for phase 6 also the terminal's hooks in `crates/app/**` (tab kind, ⌃`, palette actions, pool strip entry) | Terminal tab: prompt, input editor, completion, history search, blocks, copy, status header, file commands' I/O |
| **orchestrator** | `Cargo.toml`, `Cargo.lock`, `CLAUDE.md`, `docs/**` (except `docs/screenshots`), `.claude/**` | Contracts, integration, review, git |
| **developer agents** (from 25 Dec 2026) | `dev/code-tools/**` (not db-owner's, unlike the rest of `dev/**`), the `code-atlas` entry in `.mcp.json` | Code Atlas, the code exploration tool: image, `run.sh`, pin. Only developer agents maintain it; the app never depends on it |

## Dependency direction

Each crate's direct Jnana dependencies, from its `Cargo.toml` (tests' own dependencies left out):

```
app          ─> explorer, schema, scripts, query, terminal, activity, connections, ui, db,
                update, report, codemode, mocks (feature `mocks`)
query        ─> terminal, activity, scripts, connections, ui, db
terminal     ─> connections, ui, db, report
explorer     ─> connections, ui, db
schema       ─> connections, ui, db
scripts      ─> connections, ui, db
mocks        ─> query, ui, db
connections  ─> ui, db
activity     ─> ui, db
ui           ─> db                      (and gpui-kit)
db           ─> report                  (no UI)
e2e          ─> db                      (the end-to-end runner, not part of the app)
report, update, codemode ─> no Jnana crate
shots        ─> tests' dependencies only (screenshots)
```

## Contracts

### `jnana-ui` (shell-owner)

```rust
pub fn init(cx: &mut App);                    // Jnana themes, tokio runtime, actions + key bindings
pub fn on_tokio<F>(cx: &App, fut: F) -> impl Future<Output = F::Output> + 'static
where F: Future + Send + 'static, F::Output: Send + 'static;   // await from cx.spawn
pub mod actions {                             // namespace "jnana"
    RunStatement, RunScript, CancelRun, NewTab, CloseTab, NewConnection,
    OpenPalette, OpenPreferences, ToggleSidebar, ToggleActivity, Quit
}
```

Key bindings (`secondary-` = ⌘ on macOS, Ctrl elsewhere): ⌘K palette, ⌘; and
⌘, preferences, ⌘↵ run statement, ⌘⇧↵ run script, Esc cancel (only while
running), ⌘T new tab, ⌘W close tab, ⌘N new connection, ⌘B sidebar, ⌘J
activity, ⌘Q quit. ⌘/ unbound for now.

### `jnana-connections` (shell-owner)

```rust
pub fn init(cx: &mut App);                    // loads profiles via jnana_db::store
pub struct Connections;                       // Entity, EventEmitter<ConnectionsEvent>
impl Connections {
    pub fn global(cx: &App) -> Entity<Connections>;
    pub fn profiles(&self) -> &[ConnectionProfile];
    pub fn active(&self) -> Option<Uuid>;
    pub fn set_active(&mut self, id: Uuid, cx: &mut Context<Self>);   // connects if needed
    pub fn status(&self, id: Uuid) -> ConnStatus;
    pub fn connection(&self, id: Uuid) -> Option<Arc<jnana_db::Connection>>;
    pub fn connect(&mut self, id: Uuid, cx: &mut Context<Self>);
    pub fn activity(&self) -> &jnana_db::ActivityLog;
    pub fn row_limit(&self) -> usize;
    pub fn notify_activity(&mut self, cx: &mut Context<Self>);     // after any statement ran
    // Shared schema cache: explorer fills it; ⌘K palette and editor completions read it.
    pub fn schema(&self, id: Uuid) -> Option<Arc<jnana_db::SchemaSnapshot>>;
    pub fn set_schema(&mut self, id: Uuid, snapshot: jnana_db::SchemaSnapshot, cx: &mut Context<Self>);
}
pub enum ConnStatus { Idle, Connecting, Connected, Failed(String) }
pub enum ConnectionsEvent { ProfilesChanged, StatusChanged(Uuid), ActiveChanged(Option<Uuid>), ActivityChanged, SchemaChanged(Uuid) }
pub fn open_connection_dialog(edit: Option<Uuid>, window: &mut Window, cx: &mut App);
```

### `jnana-query` (query-owner)

```rust
pub struct QueryTab;                          // Entity, Focusable, EventEmitter<QueryTabEvent>
impl QueryTab {
    // also: connection(cx), set_connection, editor(), output_kind()/set_output_kind(OutputKind)
    pub fn new(connection: Option<Uuid>, sql: String, run_now: bool, window: &mut Window, cx: &mut Context<Self>) -> Self;
    pub fn title(&self) -> SharedString;
    pub fn is_running(&self) -> bool;
    pub fn run_statement(&mut self, window: &mut Window, cx: &mut Context<Self>);
    pub fn run_script(&mut self, window: &mut Window, cx: &mut Context<Self>);
    pub fn cancel(&mut self, cx: &mut Context<Self>);
}
pub enum QueryTabEvent { TitleChanged, RunningChanged, CursorMoved { line: usize, col: usize } }
```

The tab handles `RunStatement`, `RunScript`, `CancelRun` when focused; the
shell's title-bar buttons call the methods on the active tab.

### `jnana-activity` (query-owner)

```rust
pub struct ActivityView;                      // Entity; observes Connections for ActivityChanged
impl ActivityView { pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self; }
```

### `jnana-explorer` (explorer-owner)

```rust
pub struct Explorer;                          // Entity, EventEmitter<ExplorerEvent>
pub fn init(cx: &mut App);                    // binds explorer key bindings; app calls at startup
impl Explorer { pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self; }
pub enum ExplorerEvent { OpenQuery { connection: Uuid, sql: String, run: bool } }
pub mod actions { PreviewRows, CopyName, CopyQualifiedName, RefreshSchema }   // palette may reuse
pub const TREE_CONTEXT: &str = "ExplorerTree";
```

The explorer calls `jnana_connections::open_connection_dialog` for “+”, and
`Connections::set_active` when a connection row is chosen.

### `jnana-db::console` (db-owner, phase 6)

This module is engine-aware console behaviour with no UI and no file I/O. The terminal does the file I/O itself. Extend it freely, but don't rename it.

```rust
pub mod console {
    pub struct Console;                          // one per terminal tab: settings (\x, \timing, \pset, SERVEROUTPUT,
                                                 // LINESIZE…), variables / DEFINEs, Oracle buffer, MySQL delimiter
    impl Console {
        pub fn new(engine: Engine) -> Self;
        pub fn prompt(&self, s: &PromptState) -> String;     // native: "nfs=>", "nfs=*>", "nfs=!>", "MariaDB [shop]>", "SQL>"
        pub fn completeness(&self, input: &str) -> Completeness;  // Complete | NeedMore (terminator, \g, "/", delimiter)
        pub fn parse(&mut self, input: &str) -> Vec<Step>;   // substitution (&, :var) applied
        pub fn format(&self, result: &QueryResult) -> String; // the engine client's text output (aligned, \x/\G, SQL*Plus)
    }
    pub enum Step {
        Sql { text: String, expanded: bool },
        Meta(Meta),                  // \d…, DESCRIBE, SHOW, status…: run via `describe` below
        File(FileOp),                // the terminal performs it, then feeds text back through parse
        Edit { text: String },       // \e, EDIT: open in the scratch tab
        Output(String),              // \echo, PROMPT, setting changes
        Refused { command: String, why: String, instead: String },   // programs, STARTUP, CONNECT…
        Unsupported { command: String },                            // never sent as SQL
    }
    pub enum FileOp { Execute { path, relative }, LoadStatement { path }, ReadData { path, table, format },
                      WriteOutput { path: Option<PathBuf> }, WriteStatement { path }, WriteData { query, path, format } }
    pub async fn describe(session, meta: &Meta) -> Result<String>;   // catalog queries, formatted natively
    pub async fn copy_in(session, table, columns, format, data_text, RunRequest) -> Result<Gated<u64>>;  // the terminal reads the file
    pub async fn copy_out(session, query, format, RunRequest) -> Result<Gated<Copied { text, rows, elapsed }>>;  // the terminal writes it
    pub async fn server_output(session) -> Result<Vec<String>>;   // Oracle DBMS_OUTPUT, then console.server_output(lines)
    // As built (37b39d5, 3f7af34): format(result, expanded); Step also has Input, Error, Watch, Quit;
    // follow_up / observe / txn_ended / parse_script / continuation_prompt / copied / server_side_file helpers.
}
// pool.rs: a dedicated terminal connection, held for the tab's life and never counted in the pool limit;
// pool snapshots list it under `terminals`.
pub async fn Connection::open_terminal(&self, borrower) -> Result<TerminalSession, OpenSessionError>;
// TerminalSession derefs to Arc<UserSession>; drop closes it (rolling back). Runs: session.start_console(text, row_limit, RunRequest).
// Terminal SessionIds are 101 and up (SessionId::is_terminal()), shown as T1, T2, …
```

## Pipeline

| Stage | db-owner | shell-owner | query-owner | explorer-owner |
|---|---|---|---|---|
| 1 (now) | sqlx/Oracle fixes, store, live tests | `ui` + `connections` contracts (unblocks all) | QueryTab + ActivityView | Explorer sidebar |
| 2 | streaming fetch, `SchemaSnapshot`, Oracle break-marker cancel, `is_alive` | app shell hosting all views, palette, preferences, dialog | streaming grid, export, completions | shared schema cache via `Connections` |
| 3 | perf benchmarks per engine | integration runs + screenshots vs prototype | polish from screenshot review | polish from screenshot review |

Build discipline: owners never run cargo. `script/build-service.sh` is the single builder:
request with `touch .build/queue/<owner>` (batched, 20 s debounce), read `.build/done/<owner>` and
`.build/out/<crate>.txt`; `touch .build/queue/full` for a binary build.
### `jnana-history` (query-owner, phase 7; removed in phase 23)

The read-only Result history tab and its comparison of two runs were removed in phase 23, with the `crates/history` crate, the openers (`QueryTabEvent::ShowHistory`, `TerminalEvent::ShowHistory`, the palette, the editor menu, Activity's "Show runs"), the automation tool `history_read` and the kept-result preferences. Jnana no longer saves result sets; the run records, statement names, Recent queries (⌘Y) and the terminal's shared history stay in `jnana_db::history`. A saved session that has such a tab restores without it. The phase 7 contract is in git history.

## Phase 11b: found connections, the Connections palette scope, one start view

Boards (canvas "Jnana v2 phase 1"; the JS canvases were removed in phase 24):
`ConnStartScanning`, `ConnStartLater`, `ConnStartNothing` (start view),
`ConnPlusMenu`, `ConnPlusSwitch`, `ConnPlusScanning` (palette scope),
`ConnFindSources` (where Jnana looks), `ConnEditRefused` (sign-in strip),
`ConnEntryPoints` (every way in). Copy on the boards is the copy in the app.

### `jnana_db::found` (db-owner)

The scanner. No UI, no gpui. Reads only; never writes outside Jnana's own
files; never sends anything off the computer except the read-only sign-in
try to the database's own host.

```rust
pub mod found {
    /// One place Jnana reads. `id` is stable ("dbeaver", "pgpass", "docker", …).
    pub struct Place { pub id: &'static str, pub label: &'static str, pub group: PlaceGroup,
                       pub paths: Vec<PathBuf>, pub switchable: bool }
    pub enum PlaceGroup { SqlClients, CommandLine, YourFiles, RunningHere }
    pub struct ScanOptions { pub home: PathBuf, pub shell_history: bool, pub project_dirs: Vec<PathBuf>,
                             pub forgotten: HashSet<String> /* keys */ }
    pub fn places(opts: &ScanOptions) -> Vec<Place>;      // in board order, 17 rows on Linux

    /// Where one connection was found.
    pub struct SourceRef { pub place: &'static str, pub label: String /* "DBeaver", ".env in ~/code/shop-api" */,
                           pub detail: Option<String> /* "SSH through bastion", "line 4" */, pub has_password: bool }
    /// A connection found, ready to import (password filled when a place had one).
    pub struct Candidate { pub key: String, pub profile: ConnectionProfile, pub sources: Vec<SourceRef>,
                           pub needs_you: Vec<String> /* "Needs AWS sign-in", "Keyring asks you first" */,
                           pub scripts: usize, pub history: usize }
    /// Engine + host + port + database + user, lowercased; "localhost"/"127.0.0.1" equal.
    pub fn key(p: &ConnectionProfile) -> String;

    pub enum ScanEvent {
        PlaceStarted(&'static str),
        Found(Candidate),                 // a key seen again arrives again: merge sources (dedupe)
        PlaceDone { place: &'static str, found: usize, note: Option<String> /* "not installed", "2 open", error */ },
        Finished,
    }
    /// Runs every place, a few at a time, on tokio; events as they happen. Dropping the receiver stops it.
    pub fn scan(opts: ScanOptions) -> tokio::sync::mpsc::Receiver<ScanEvent>;

    pub enum SignIn { Untried, Trying, Ok { user: String, server: String }, NoPassword,
                      Refused { message: String, server: Option<String> }, Unreachable { message: String },
                      NeedsYou { what: String } }
    /// Connects read only with a short limit (5 s), runs nothing but the handshake and
    /// a version query, disconnects. Never retries.
    pub async fn try_sign_in(p: &ConnectionProfile) -> SignIn;
}
```

(`found::Origin` is not re-exported at the root: `jnana_db::Origin` is the activity log's.)
`ConnectionProfile` gains `pub origin: Option<found::Origin>` (serde default, old
stores load): `Origin { key, sources: Vec<SourceRef>, imported_at: SystemTime,
last_sign_in: Option<(SignInKind, SystemTime)>, scripts, history }` so found
connections keep where they came from. `discover::local()` stays for the
dialog and becomes the Docker and Ports readers. DBeaver reuses
`import::dbeaver`. Readers on Linux: Docker/Podman, ports, DBeaver,
DataGrip/JetBrains (`dataSources.xml` + `.idea`), pgAdmin 4 (`pgadmin4.db`
servers table), MySQL Workbench (`connections.xml`), SQL Developer
(`connections.json`), SQLTools/Azure Data Studio (`settings.json`),
Beekeeper/DbVisualizer/SQuirreL (best effort), `~/.pgpass`,
`pg_service.conf`, pgcli config, `~/.my.cnf`, `~/.mylogin.cnf` (obfuscated
format), mycli, `tnsnames.ora` (reuse `tns`), SQLcl, usql, shell history
(psql/mysql/sqlplus/usql command lines, never passwords), project files
(`.env`, `docker-compose.yml`, `database.yml`, `DATABASE_URL`), environment
variables, `~/.ssh/config` LocalForward to a database port. macOS/Windows-only
clients (TablePlus, Navicat, HeidiSQL, Postico, Sequel Ace) are listed as
places only where they exist. Each reader has a unit test from a fixture.

### `jnana_connections::Discovery` (shell-owner)

A global entity that owns scanning, auto-import and sign-in state.

```rust
pub struct Discovery;  // Entity, global
impl Discovery {
    pub fn global(cx: &App) -> Entity<Self>;
    pub fn progress(&self) -> &Progress;   // running, places: Vec<PlaceStatus{id,label,state,found,note}>,
                                           // done, total, now: Option<String>, found, finished_at
    pub fn sign_in(&self, id: Uuid) -> SignIn;          // from this run or the profile's last_sign_in
    pub fn is_fresh(&self, id: Uuid) -> bool;           // arrived in the running scan, not yet settled
    pub fn scan_again(&mut self, cx: &mut Context<Self>);
    pub fn stop(&mut self, cx: &mut Context<Self>);
    pub fn forget(&mut self, id: Uuid, cx: &mut Context<Self>);   // delete + remember key
}
pub enum DiscoveryEvent { Changed }
```

First launch (no `scanned_once` in settings) scans by itself; later only on
Scan again. Each `Found` is saved to `ProfileStore` at once (merged by key
into an existing found profile, never over one the user made or edited),
then `try_sign_in` runs (4 at a time). The start view (no connection tab
open) is the boards' `ConnStart*`; the first-run Welcome dialog is gone.
⌘N and the + after the tabs open the palette at `Scope::Connections`
(`palette::open_palette_in`); ⌘N while that scope is open opens the New
connection dialog. Status bar shows the scan progress while it runs
(click: the palette at Connections); the + has a dot while it runs.

### Palette `Scope::Connections` (explorer-owner)

Prefix `+`, label "Connections", between Tabs and Tables. Groups: Open (last
used first; "This tab" marked, never selected first; the previous tab
selected when opened), Saved (user-made, last used first), "Found on this
computer, imported" (signs in, needs you, no password, refused, can't
reach). Row: engine glyph, name, environment, `host:port/db`, sign-in status
on the right; `just found` tint while `is_fresh`. Top strip: progress with
Stop while scanning, else "Looked in 14 places … · N found · Where Jnana
looks…" with Scan again (⌘R in this scope). Last row "+ New connection…"
(⌘N again). The details panel: for found/saved — found in, sign-in, host,
database, server, through (SSH), TLS, environment, password from, comes with;
for open — last on it, sessions, transaction, tabs, database, server, agent,
environment, plus the open-transaction warning; for refused — what the
server said and the fix. Enter: switch/connect (no working password: Edit
at Password); ⌘Enter: Edit connection; ⌘K actions: Connect, Edit…,
Duplicate…, Copy connection string, Forget (open: Switch to, New terminal,
Edit…, Disconnect). In All, connections are a group. Action "Scan for
databases".

## Phase 11d: import from DBeaver, the imported context, 11b gaps

Boards (canvas "Jnana v2 phase 1", since removed): `ConnImportFind`,
`ConnImport1`, `ConnImport2`, `ConnImport3` (the import, when the scan could not
read DBeaver or the user asks for it), `ConnImported` (Often used tables,
History "From DBeaver"), `ConnFindSources` (the full Where Jnana looks).
Copy on the boards is the copy in the app, with one change: DBeaver's query
history lives in its own H2 database, which Jnana cannot read (11c). Step 1's
"Query history" row reads "Statements from its scripts" and says: "DBeaver keeps
its run history in its own database, which Jnana can't read. The statements in
its scripts go to History instead, marked From DBeaver." Counts are statements.

### db-owner (`crates/db/**`)

```rust
// history
pub enum RunSource { …, Imported { from: String /* "DBeaver" */, path: Option<PathBuf>, line: Option<u32> } }
pub enum SourceKind { …, Imported }        // label "From DBeaver" for from == "DBeaver"; code 6
pub struct ImportedStatement { pub connection: Uuid, pub engine: Option<Engine> /* pass it */, pub sql: String, pub path: Option<PathBuf>,
                               pub line: Option<u32>, pub at: DateTime<Local> /* file mtime */ }
impl History {
    /// Adds statements as known queries with no run ("not run in Jnana yet").
    /// Same text on the same connection is one query; returns how many were new.
    pub fn import_statements(&self, from: &str, statements: Vec<ImportedStatement>) -> Result<usize>;
    /// Undo: removes what one import added (queries that have still no run).
    pub fn remove_imported(&self, from: &str, connection: Uuid) -> Result<usize>;
    /// Tables the connection's queries use, most used first: runs in the last
    /// `days` count each; an imported statement counts once. Uses the SQL parser.
    pub fn often_used_tables(&self, connection: Uuid, days: u32, limit: usize) -> Result<Vec<OftenUsed>>;
}
pub struct OftenUsed { pub schema: Option<String>, pub table: String, pub uses: u64 }
// QuerySummary gains `source_kind: SourceKind` of its latest run or import, `runs == 0` when imported only.
// QuerySummary gains `imported: Option<ImportedFrom>`; `pub struct ImportedFrom { pub from: String, pub path: Option<PathBuf>,
//   pub line: Option<u32>, pub at: DateTime<Local> }`, Some for an imported query and kept after it runs.
// An imported statement is a query row only (run_count 0), never a run row.

// import::dbeaver
pub struct PlanRow { pub imported: Imported, pub key: String /* found::key */,
                     pub existing: Option<Uuid> /* same key already in Jnana: adds only scripts and statements */,
                     pub scripts: usize, pub statements: usize, pub environment: Environment /* dev/test/prod mapped */ }
pub fn plan(found: &Found, existing: &[ConnectionProfile]) -> Vec<PlanRow>;
/// Splits a script into statements (reuse the editor's splitter) for import_statements.
pub fn statements(script: &Script) -> Vec<(String, u32 /* line */)>; // engine guessed
pub fn statements_as(script: &Script, engine: Engine) -> Vec<(String, u32)>; // prefer this

// profile
ConnectionProfile gains `last_used: Option<SystemTime>` (serde default) and
`ConnectionProfile::touch()`; `ProfileStore::touch(id)` is shell-owner's (crates/connections); `Origin.last_sign_in` is "Signed in last time".
```

### shell-owner (`crates/connections/**`, `crates/app/**`, `crates/scripts/**`)

- The import dialog, 4 pages (`ConnImportFind` only when no workspace is found,
  then `ConnImport1` → `2` → `3`). Step 2 tries each saved password with
  `found::try_sign_in` (4 at a time) and shows the result live; rows whose key is
  already in Jnana are unticked and "Already in Jnana: adds N scripts"; unsupported
  engines are listed greyed. Import saves profiles (origin place "dbeaver",
  folders become groups), copies scripts into each connection's script folder under
  `DBeaver/` keeping `relative`, and calls `History::import_statements`.
  Step 3 shows each connection (Signs in, Refused, Asks first time, Not tried,
  Needs you) with its Often used tables and Open; "Undo import" removes the
  profiles, copied files and imported statements until Jnana quits.
- The import dialog is a fallback only: it opens only when the auto-import could
  not bring DBeaver in (workspace not found, or found but unreadable). When the
  scan read DBeaver, the auto-import already brought its connections, scripts
  and statements, and no door to the dialog is shown.
  Doors (`dialogs::import_dbeaver(window, cx)`), all shown only in that case:
  the start view's "Find DBeaver…", the Where Jnana looks DBeaver row
  ("Import from DBeaver…"), and the palette action.
- The scan's auto-import of a DBeaver-found connection also brings its scripts
  and statements (once per key; never twice).
- Where Jnana looks becomes `ConnFindSources`: every place with what it found or
  why not, paths, and the two switches (shell history, project folders, kept in
  `discovery.txt`), Scan again.
- 11b gaps: saved rows last used first (`ProfileStore::touch` on connect);
  "Signed in last time"; selected row fill clipped to the list's corners;
  `crates/app/tests/title_bar.rs` against the new + wrapper.

### explorer-owner (`crates/explorer/**`, `crates/app/src/palette*`)

- Sidebar: a "Frequently opened" section after Favorites (replaced "Often
  used"): top 5 tables and views from `History::frequently_opened(conn, 30, ..)`
  (opens recorded by `record_table_open` plus runs), their counts, "last 30
  days" on the header; hidden when empty; refreshed on History changes.
- Palette: action "Import from DBeaver…", listed only when the last scan could
  not read DBeaver (Discovery says so); Connections in the All scope's empty
  view; "Signed in last time" and saved rows last used first (from `last_used`).

### query-owner (`crates/query/**`, `crates/history/**`, `crates/activity/**`)

- History tab: the source filter gains "From DBeaver"; imported queries show
  "From DBeaver script, not run in Jnana yet" with the script's name and line,
  and their kept file time; Run opens them in a tab.
- Editor completion: tables in `often_used_tables` rank first, labelled
  "table · often used".

## Phase 11f: the Connections page, groups, Opens in, no source labels, QA fixes

Boards (connections canvas, since removed): `ConnPage`, `ConnPageManage`,
`ConnGroups`, `ConnEditGroupSchema`, `ConnOpensIn`, `ConnGroupsEntry`, `ConnNoSource`.
Approved by the user. Rules:
- Imported and found connections are plain Jnana connections. Where one came
  from is shown ONLY while importing: the scan in progress (places column,
  "just found", status bar), Where Jnana looks, and the Import from DBeaver
  pages. Nowhere else: no Found/Saved split, no "Found in", no "from DBeaver",
  no `DBeaver/` script folder, no "From DBeaver" in History. `origin` stays in
  the profile for decisions (merge, skip deleted, try another saved password).
- Relaunch always shows the start view; Jnana does not reopen connections.

### db-owner
```rust
ConnectionProfile.group: Option<String>      // "Shop", "prod/finance" ('/' nests); serde default
ConnectionProfile.opens_in: Option<String>   // schema; serde default
```
- On connect: PostgreSQL `search_path` = `opens_in` first, then the configured
  `search_path` or the server's; Oracle `ALTER SESSION SET CURRENT_SCHEMA`;
  MySQL/MariaDB ignore it (the database is the schema).
- `import::dbeaver::plan`: `group` from the folder path, `opens_in` and
  `database` from DBeaver's default catalog/schema.
- `SourceKind::Imported` label becomes "Not run yet"; `ImportedFrom::label()` likewise.
- A found or imported profile with no password gets `PasswordSource::Ask` (QA #3).

### shell-owner (`crates/ui`, `crates/connections`, `crates/app` except palette, `crates/scripts`)
- `ProfileStore`: `set_group(id, Option<String>)`, `groups() -> Vec<(String, usize)>`,
  `rename_group(from, to)`, `ungroup(path)` (its connections move up a level),
  `delete_group(path, delete_connections: bool)`, `delete(id)` (also tells
  Discovery to forget the key), and folded groups kept per window state:
  `is_folded(path)`, `set_folded(path, bool)`. Events on change.
- Action `ShowConnectionsView` bound to secondary-shift-o (global, unused);
  the side panel rail gets Connections first, above Database (the page itself
  is explorer-owner's view; shell hosts it as the other pages).
- Edit/New connection, Connection page: Group (combobox: groups, No group,
  "New group “…”") and Opens in under Database (schemas from the server when it
  signs in, else typed; hidden for MySQL/MariaDB). PostgreSQL session page
  shows search_path as "sales, then the server's path" when Opens in is set.
- Start view: Open, then connections by group (no Found/Saved), rows without
  source lines (address, last used); Move to group… in row actions; sources
  only in the places column while scanning.
- Import copies scripts into the connection's folder keeping DBeaver's subfolders
  (no `DBeaver/`); folders become groups; step 2 copy "Folders become groups".
- Edit dialog: drop "found in …" from the sign-in strip; a refused password says
  "Jnana has another saved password for it: Try it".
- Relaunch shows the start view (no auto-reopen).
- QA fixes: #1 Open with no password asks (Ask each time; header shows Open only
  once connected); #2 saving a password on a found connection updates its status;
  #4 Find DBeaver… opens at once; #7 long paths middle-ellipsized with the full
  path on hover; #8 import copy explains "Connection only" (scripts not linked to
  a connection go to the first selected connection's folder, or say so); #11 MariaDB
  shows "MariaDB" once known; #13 "Where Jnana looks…" styled as a link.

### explorer-owner (`crates/explorer`, `crates/app/src/palette*`)
- The Connections page (`ConnPage`, `ConnPageManage`): toolbar (New connection,
  New group, Look for databases), filter (names, groups, hosts, databases), Open
  section in tab order with tab counts, then every connection by group with the
  open dot; Enter/click switches to the open tab or connects in a new tab (never
  a second tab); warnings only (refused, no password, can't reach); drag onto a
  group or between rows; F2 rename (page context only); menus as on the board;
  ← → fold; footer "Looked for databases on this computer … Where Jnana looks…".
- Palette Connections scope: Open, then connections by group (`ConnGroups`), no
  sources in rows or details, ⌘K "Move to group…", typing a group name lists it.
- Database page: starts on `opens_in` schema expanded with "opens here"; schema
  right-click "Open <connection> in <schema>" sets `opens_in`.
- Frequently opened header "last 30 days" (was "uses, 90 days", QA #12).

### query-owner (`crates/query`, `crates/history`, `crates/activity`)
- History: filter "Not run yet"; imported rows read "A statement from
  refund_audit.sql, line 12, not run yet"; never "ran" for one never run (QA #9).
- Location row schema menu: "Make this the default" sets the connection's `opens_in`.

### Phase 11f amendment: Not answering (boards ConnStartDown, ConnRefusedClean, ConnReachEntry; approved)

Rules: a reachability check is a plain TCP connect to the saved host:port (the SSH host for tunnelled profiles), 2 s timeout, all profiles in parallel, never a sign-in. It runs only at launch, on Scan again (incl. palette ⌘R) and on Check again; never on a timer or in the background. Ochre = Not answering; red stays for a refused password. No new shortcuts.

- **db**: `found::reach` module: `enum Reach { Checking, Answering, NotAnswering { at: SystemTime, detail: String } }`; `ConnectionProfile::reach_target() -> Option<(String, u16)>` (SSH host when tunnelled); `async fn check(host, port, timeout) -> Reach`; `async fn check_all(&[ConnectionProfile]) -> Vec<(Uuid, Reach)>`. Connect errors: drop the raw `(os error N)` suffix; refused reads "Connection refused".
- **shell**: `Discovery::reach(id) -> Reach`, `Discovery::check_again(cx)` (emits `DiscoveryEvent::Reach`), run at launch and from `scan_again`. Start view: row status (Checking… / Not answering / quiet when answering), the summary line naming the ports with a Check again link, the selected row's note + Check again + Connect anyway; Ports place reflects this launch. Connection tab: ochre dot instead of the red ×, no reconnect icon on the tab; status bar one line "<conn> isn't answering. Tried at HH:MM." + dropdown statuses include Not answering.
- **explorer**: Database sidebar failure panel: header names the connection only (no Edit connection…/Reconnect there); panel = ochre "Not answering" title (or red for a refused password), plain cause, "Connection refused, tried 10:07 and 10:08", buttons Try again + Edit connection…. Connections page rows and the palette Connections scope show Not answering from `Discovery::reach`; page row menu gets Check again.

### Phase 11f amendment: Database marks (boards ConnEngineMarks, ConnEngineMarksWhere; approved, option 2)

Each connection shows its database's mark instead of the two-letter glyph, everywhere a connection is named. Marks take `muted_foreground`; an open or selected row's mark takes `foreground`. No brand colors. MariaDB shows the sea lion once known; until then a MySQL-family connection shows the dolphin. Shapes: Simple Icons 13.21.0 (CC0: postgresql, mariadb, oracle) and Devicon 2.16.0 (MIT: mysql-original, the dolphin); a NOTICE next to the SVGs records sources and licences and that the logos remain their owners' trademarks.

- **db**: `ConnectionProfile.server_flavor: Option<Flavor>` (`Flavor::{MySql, MariaDb}`; serde default, skipped when None; not part of connect settings). Set it from the server version on every successful connect (shell saves the profile), from DBeaver's driver id (`mariadb`) on import and scan, and from the port check / Ports reader greeting when it says MariaDB. `ConnectionProfile::mark(&self) -> EngineMark` with `EngineMark::{Postgres, MySql, MariaDb, Oracle}`.
- **shell**: SVGs under crates/ui/assets/icons/engines/ (+ NOTICE.md); `AppIcon::{EnginePostgres, EngineMySql, EngineMariaDb, EngineOracle}` and `jnana_ui::engine_mark(EngineMark) -> Icon`. Use it in: start view rows (replacing `start_view.rs:328`), New connection engine cards (`dialog/start.rs:304`; the MySQL or MariaDB card shows both), connection tabs (mark before the name, status dot after), Database sidebar header, status bar before the server version, + dropdown rows. Persist `server_flavor` after connect.
- **explorer**: Connections page rows (`connections.rs:849`) and palette rows (`palette/view/conns.rs:316, 413`) use `engine_mark`; drop `engine_glyph`.
