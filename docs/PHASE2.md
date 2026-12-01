# Phase 2: scripts, statements, grid, safe edits

Approved canvas: "Jnana v2 phase 2: scripts, grid, edits"
https://claude.ai/artifact/MWViNqunZTJmFuNSw3S28d. A local copy of every board is in
`/tmp/claude-0/-home-user-Jnana/fa6c49f0-19aa-5f0b-a7d3-2122f911c66e/scratchpad/p2/project/`.
`Shell.dc.html` is the spec: it holds every scene, its exact copy, sizes and tokens.
Each `<Board>.dc.html` sets `scene="…"`, and `canvas.json` holds each board's caption.
The app must match the boards. Use tokens only, as in `docs/DESIGN.md` and the gpui-kit skills.

## Working rules (phase 2 replaces OWNERSHIP rule 3)

- Edit only your paths (see the table below). If you need a change elsewhere, write it down in your report.
- **Never run cargo, never touch `.build/`, and never switch, create or push branches.** The orchestrator builds.
  - When a batch is ready to compile, `touch .build/ready/<owner>`.
  - The orchestrator then runs a check and sends you the diagnostics, which are also in `.build/out/<crate>.txt`.
  - Keep working while you wait.
- **Commit your own paths only**: `git add <your paths> && git commit -m "…" -- <your paths>`. If `index.lock` exists, retry after a moment.
  - End every commit message with the two attribution lines the orchestrator gives you.
  - Commit every finished, compiling unit of work.
- **Tests**: add unit tests and headless UI tests (`crates/app/tests/ui.rs` patterns, `TestWindowExt`) for your features. The orchestrator runs them.
- **Running the app**: you may launch the existing `target/debug/jnana` for screenshots with `script/ui-shot.sh` on your own display (scripts :96, query :97, grid :95, shell :98). Never build it.

## Owners

| Owner | Paths | Scope |
|---|---|---|
| scripts | `crates/scripts/**` (new crate; the orchestrator adds it to the workspace) | Per-connection script folders, file tree, file ops, header comment, table-script paths, autosave writer, disk watching, the Scripts sidebar view |
| editor | `crates/query/src/tab.rs`, `crates/query/src/tab/**`, `crates/query/src/logic.rs`, `crates/query/src/lib.rs`, `crates/query/src/statements.rs` (new), `crates/query/src/file.rs` (new) | File-backed tabs, statement gutter, run file, ⌘1–⌘9, ⌘E Statements dialog, removing the read-only line |
| grid | `crates/query/src/grid.rs`, `crates/query/src/table_query.rs` (new), `crates/query/src/find.rs` (new), `crates/query/src/edit.rs` (new), `crates/query/src/export.rs`, `crates/query/src/formats.rs`, `crates/db/**` | Table query bar (pills/SQL), filter popover, header and cell menus, limit, client-side sort/filter, find, paging, edit mode, review; db: filtered table SQL, `apply_edits` |
| shell | `crates/ui/**`, `crates/connections/**`, `crates/app/**`, `crates/explorer/**` | Actions and keymap, sidebar rail and views, refresh, selection sync, workspace wiring for scripts (open, save, save as, close prompt, ⌘O, drop), Preferences › Scripts, palette entries |
| orchestrator | root `Cargo.toml`, `Cargo.lock`, `docs/**`, `CLAUDE.md`, git, builds | Contracts, review, builds, merging, push |

Contract points between `tab.rs` (editor) and the results view (grid): the grid owner may make small edits inside `tab.rs`, limited to the results and table-query render and the run hooks. Re-read the file just before each edit, because the editor owner edits it too.

## Contracts

### Actions (shell adds these first, in `crates/ui/src/actions.rs`, and commits early)
- `RunStatementN(usize)`: ⌘1–⌘9.
- `RunTableQuery`: ⌘0, already exists.
- `RunScript`: ⌘⇧↵, already exists. Its labels become "Run file".
- `OpenStatements`: ⌘E.
- `SaveScript`: ⌘S.
- `SaveScriptAs`: ⌘⇧S.
- `OpenScriptFile`: ⌘O.
- `ShowDatabaseView`: ⌘⇧D.
- `ShowScriptsView`: ⌘⇧E.
- `RefreshSidebar`: ⌘R and F5.
- `FindInResults`: ⌘F while the grid has focus; the editor's own ⌘F still works there.
- `ToggleEditMode`: no default key.
- `SaveAll`: ⌘⌥S. It flushes every tab of the front connection tab only through `QueryTab::save_now`, and asks for a location for never-saved tabs in Ask mode. Quit and window close flush without dialogs.

All of them also appear in the Preferences shortcut list and the palette.

### `jnana-scripts` (scripts)
```rust
pub fn init(cx: &mut App);
pub struct Scripts; // global Entity, EventEmitter<ScriptsEvent>
impl Scripts {
    pub fn global(cx: &App) -> Entity<Scripts>;
    pub fn folders(&self, conn: Uuid) -> Vec<ScriptFolder>;        // the connection's Jnana folder first, then the folders the user added
    pub fn add_folder(&mut self, conn: Uuid, path: PathBuf, cx);     // per connection, never shared
    pub fn remove_folder(&mut self, conn: Uuid, path: &Path, cx);    // unlists only; deletes nothing
    pub fn jnana_folder(&self, conn: Uuid, cx: &App) -> PathBuf;   // <root>/<connection name>/ ; root comes from prefs (~/Documents/Jnana)
    pub fn table_script_path(&self, conn: Uuid, db: &str, schema: &str, table: &str, cx: &App) -> PathBuf; // <jnana>/<db>/<schema>/<table>.sql
    pub fn new_script_path(&self, conn: Uuid, title: &str, cx: &App) -> PathBuf; // "Query 3.sql", or "Query 3 (2).sql" if that name is taken
    pub fn refresh(&mut self, conn: Uuid, cx);
}
pub struct ScriptHeader { pub connection: String, pub database: String, pub table: String /* schema.table */ }
pub fn parse_header(text: &str) -> Option<(ScriptHeader, &str /* body */)>; // "-- jnana: table-tab connection=… database=… table=…"
pub fn write_header(h: &ScriptHeader, body: &str) -> String;
pub struct Autosaver; // debounced write (about 600 ms); reports Saved / Failed(String); write via temp file + rename
pub fn watch(path) -> ...; // change events; a change Jnana made itself must not count as an outside change
pub struct ScriptsView; // the sidebar view; emits ScriptsViewEvent::{OpenFile(PathBuf), …}
impl ScriptsView { pub fn reveal(&mut self, path: Option<&Path>, cx); pub fn set_connection(&mut self, conn: Option<Uuid>, cx); pub fn set_no_file_note(&mut self, table: Option<SharedString>, cx); }
pub enum SaveNewMode { JnanaFolder /* default */, Ask }; // read and written through Scripts; Preferences › Scripts (shell) shows it
```
- File operations: New script, New folder, Rename, Duplicate, Reveal in Finder (open the containing folder on Linux), Move to Trash (the `trash` crate), Refresh folder, Remove from Jnana.
- Table-tab scripts have no Rename.
- Hidden folders and very large folders are skipped.
- The tree updates on its own from the watcher.

### Query tab (editor)
- `QueryTab` gets an optional `file: Option<ScriptFile>` holding the path, the state (Saved / Pending / Failed(reason)), autosave and the watcher.
  - The tab title is the file name; table-tab scripts are titled with the table name.
  - An unsaved dot shows only while a save is pending or has failed.
  - The "Changed on disk" bar (Reload / Keep mine) appears only when there are pending edits. Otherwise the tab reloads quietly.
  - The "Couldn't save … Retry" bar appears on a failed save.
- Constructors:
  - `QueryTab::open_file(path, conn, …)`. If `parse_header` matches this connection and the table exists, the result is a table tab. If the table doesn't exist, it is a regular tab with the note "public.orders not found, opened as a query tab".
  - `QueryTab::new_table(...)`: if the table script exists, load its body.
- First edit:
  - Table tab: create the table script with its header, then autosave.
  - Regular tab in `JnanaFolder` mode: create `Query N.sql`.
  - Regular tab in `Ask` mode: nothing is written until the first ⌘S.
- Table tabs no longer have a read-only line in the editor. The table query lives in the grid's table query bar. Statements are numbered from 1.
- Gutter:
  - each statement's first line shows its number;
  - the cursor's statement shows a run triangle;
  - hovering a number turns it into a run triangle;
  - the running statement shows a cancel square with a ring;
  - during a file run, finished statements show ✓ or ✗ until the next edit.
- The path bar's big button is "Run file ⌘⇧↵"; while a file runs it becomes "Cancel Esc". The separate Cancel button is gone.
- ⌘E opens the Statements dialog, styled like History (`crates/app/src/history.rs`):
  - its first row is "Table query ⌘0" in table tabs;
  - Enter runs the selected statement, ⌥Enter moves the cursor to it, Esc closes.

### Grid (grid)
- Table query model `TableQuery { filters: Vec<Filter{column, op, value}>, any: bool, sorts: Vec<(column, desc)>, limit: Option<usize> }`.
  - `jnana_db::sql::table_query(engine, target, &TableQuery) -> String` produces quoted, engine-correct literals (`FETCH FIRST` on Oracle).
- Table query bar (BAR_HEIGHT, in table tabs only), exactly as on the boards Sort, QueryBarSQL, FilterPopover, HeaderMenu, EditDisabled:
  - pills or SQL, run ⌘0, `Limit 100 ⌄` (100 / 500 / 1,000 / 10,000 / No limit), "+ Filter" popover, Clear all;
  - applying a filter, sort or limit re-runs the query;
  - dimmed, with "Showing statement N · Show table ⌘0", while the grid shows the user's own results.
- Regular tabs: sort and filter on the fetched rows only, with the note "on N fetched rows".
- Header ⌄ menu: Sort asc, Sort desc, Filter…, Hide column, Copy name.
- Cell context menu: Filter by this value, Exclude this value, Copy value.
- Find (⌘F while the grid has focus): "3 of 12", next and previous, highlighted matches.
- Paging: "Load 100 more", and "Load all" with a confirmation above 100k rows.
- Edit mode:
  - The toggle appears only in table tabs whose results come from the table query.
    - Disabled, with a reason, for a view, for a table with no primary key, and for user results ("These results come from your query. Run the table query (⌘0) to edit public.orders.").
    - Never shown in regular tabs.
  - While editing:
    - the strip shows "Editing public.orders. Changes are reviewed before they run." with the count, Discard, Review and Done;
    - a checkbox column marks rows for deletion;
    - double-click edits a cell;
    - "+ Add row" adds a row;
    - edited, new and deleted rows are tinted.
  - Review dialog: the exact SQL wrapped in BEGIN…COMMIT, with Apply and Cancel. Errors roll back with "Rolled back. Nothing was changed."
  - Done with pending changes asks Review / Discard / Cancel.
- db: `Connection::apply_edits(target, key_columns, changes) -> Result<AppliedEdits{ sql: String }>`. It runs in one transaction with engine-quoted, parameter-free literals, built from the column types.

### Shell (shell)
- Sidebar rail (40px): Database and Scripts views, using kit ghost icon buttons with tooltips.
  - Clicking the active view's icon again hides the sidebar.
  - Each view keeps its own filter, scroll position and expanded nodes.
- Each view header has a refresh button (spins while working) and responds to ⌘R / F5.
  - Database: hovering a schema shows "Refresh schema".
  - Scripts: hovering a folder shows "Refresh folder".
- Selection sync when the front tab changes, whichever view is showing:
  - Database follows table tabs, and keeps the last table otherwise.
  - Scripts selects the tab's file. If there is none, it shows the muted line "orders has no script yet. It's created when you edit the query." for table tabs, and nothing for regular tabs.
- Workspace wiring:
  - `ScriptsViewEvent::OpenFile` opens a tab, or focuses the tab already showing that file on this connection.
  - ⌘O opens a file; dropping files or folders adds them.
  - ⌘S and ⌘⇧S: the save dialog uses `cx.prompt_for_new_path`.
  - Closing a tab asks for confirmation only in Ask mode for a never-saved tab: "Query 3 isn't saved yet." with Don't save / Cancel / Save.
  - No connection: the Scripts view shows "Open a connection to see its scripts".
- Preferences › Scripts:
  - "When saving a new script": Save to the Jnana folder / Ask where to save;
  - the Jnana folder root;
  - the caption "Scripts save automatically as you edit."
- Palette: scripts by name (front connection only), "Run statement…", and the new actions.
