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
| **shell-owner** | `crates/ui/**`, `crates/connections/**`, `crates/app/**`, `crates/scripts/**` | Theme, tokio bridge, actions + keymap, connection manager + dialog, window shell (title bar, sidebar slot, tabs, status bar), ⌘K palette, Preferences, script folders |
| **query-owner** | `crates/query/**`, `crates/activity/**` | Query tab (editor, run/cancel, results grid, messages), Activity view |
| **explorer-owner** | `crates/explorer/**`, `crates/app/src/palette.rs`, `crates/app/src/palette/**` | Sidebar: connection list + schema tree, filter, preview actions |
| **orchestrator** | `Cargo.toml`, `Cargo.lock`, `CLAUDE.md`, `docs/**` (except `docs/screenshots`), `.claude/**` | Contracts, integration, review, git |

## Dependency direction

```
app ─┬─> explorer ─┐
     ├─> query ────┼─> connections ─> ui ─> gpui-kit
     ├─> activity ─┘        │
     └──────────────────────┴─> db (no UI)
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

## Pipeline

| Stage | db-owner | shell-owner | query-owner | explorer-owner |
|---|---|---|---|---|
| 1 (now) | sqlx/Oracle fixes, store, live tests | `ui` + `connections` contracts (unblocks all) | QueryTab + ActivityView | Explorer sidebar |
| 2 | streaming fetch, `SchemaSnapshot`, Oracle break-marker cancel, `is_alive` | app shell hosting all views, palette, preferences, dialog | streaming grid, export, completions | shared schema cache via `Connections` |
| 3 | perf benchmarks per engine | integration runs + screenshots vs prototype | polish from screenshot review | polish from screenshot review |

Build discipline: owners never run cargo. `script/build-service.sh` is the single builder:
request with `touch .build/queue/<owner>` (batched, 20 s debounce), read `.build/done/<owner>` and
`.build/out/<crate>.txt`; `touch .build/queue/full` for a binary build.