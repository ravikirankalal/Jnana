# Automation MCP (debug builds only)

This is a test driver for Jnana, so an agent can operate the running app while the project owner watches the window. It drives Jnana only, through the app's own actions; it never touches the rest of the machine (the one outside program it runs is macOS `screencapture`, on Jnana's own window). The first slice covers the terminal; the second every other module, plus generic reads, clicks, menus and screenshots.

## Safety

- It is compiled only into debug builds (`#[cfg(debug_assertions)]`). Release builds have no server, no `--automation-mcp` flag and no tools. (`jnana --mcp` is the agents' bridge, docs/AGENTS.md, in every build.)
- It is off unless the app is started with `JNANA_AUTOMATION=1`.
- It listens on a Unix socket, `<config dir>/automation.sock` (the config dir honours `JNANA_CONFIG_DIR`), mode 0600. A stale socket is replaced at start and removed at quit.
- Every request is logged at info: `automation: <tool> <short args>`. Passwords are never logged, nor text typed with `secret: true`.
- `JNANA_DBEAVER_DATA=<DBeaverData folder>` (only with `JNANA_AUTOMATION=1` in a debug build) makes that folder the only place Import from DBeaver and the Start view card look, so a test can use a fixture workspace without the native file picker or the user's real DBeaver files. Release builds never read it.

## Shape

```
Claude Code ──stdio MCP──> jnana --automation-mcp ──Unix socket, JSON lines──> running Jnana (debug, JNANA_AUTOMATION=1)
```

- **The app side** (`crates/app/src/automation/`): a listener thread accepts connections and reads one JSON request per line:
  - request: `{"id": n, "tool": "...", "args": {...}}`
  - reply: `{"id": n, "ok": true, "result": {...}}` or `{"id": n, "ok": false, "error": "..."}`

  Requests reach the UI thread over a channel. A foreground task holds the window handle and runs each request against the workspace, then replies.
- **The bridge** (`jnana --automation-mcp`, branched in `main.rs` before the GPUI app starts): MCP over stdio, JSON-RPC 2.0, protocol `2025-06-18`. It handles `initialize`, `notifications/initialized`, `tools/list`, `tools/call` and `ping`. Each `tools/call` is forwarded to the socket, and the result comes back as one text content item holding JSON (`isError` on failure). It has no dependencies beyond `serde_json`. If the app isn't running or the socket is missing, tools fail with "Jnana isn't running with JNANA_AUTOMATION=1".
- **Registration:** the project's `.mcp.json` has server `jnana`, whose command is `target/debug/jnana --automation-mcp`.

## Tools, first slice (terminal)

Wherever a `terminal` argument is optional, the front terminal is used.

| Tool | Args | Does | Returns |
|---|---|---|---|
| `app_state` | — | Reads the window | Connections (id, name, engine, environment, status), the active connection, and each connection's tabs (id, kind, title, front; `kind` is `query`, `terminal`, `schema` or `edit_schema`; a terminal tab also carries the link fields listed below the table; a schema tab its `table`, an Edit schema tab its `table` (none for a table not created yet), `changes` waiting and `applying`). Each open connection has `agent_status` (see the link fields) |
| `add_connection` | name, engine (`postgres`/`mysql`/`oracle`), host, port, database or service, user, password, environment | Saves a profile as the connection dialog would (password to the keychain) | Its id |
| `connect` | connection, as_person? | Makes it active and connects (one that had failed is tried again); waits until Connected or Failed (timeout 30 s). By default it is not a person's press: a refused secret is not sent again, no SSH question opens, and a connection only the person can open answers `waits_for_user`. `as_person: true` stands for their press. While an SSH card is up, `press`, `click`, `type_text`, `dispatch_action`, `menu_pick`, `palette_pick`, `grid_action`, `terminal_send` and `connect` with `as_person` are refused | Its status |
| `new_terminal` | connection? | The same as ⌃` on that connection; waits for the session to open | Terminal id, title, prompt, and the link fields below (`connected`, `link_state`, …) |
| `focus_terminal` | terminal | Brings the tab to the front and focuses its prompt | — |
| `terminal_type` | text, terminal? | Puts the text in the prompt's input as if typed, without running it | The input now |
| `terminal_send` | text, terminal?, wait_ms? (default 30,000) | Shows the text in the input for a moment (about 400 ms) so a watcher can read it, then submits it the way Enter does. Waits until nothing is running | The new blocks, as `terminal_read` returns them, with the same link fields below |
| `terminal_read` | terminal?, since_block? | Reads the terminal | Blocks (id, prompt, input, mark, lines with kind and link, statements, elapsed ms, finished, from_settings, and `at`: the user, database, schema and transaction the block ran in), the live prompt, `prompt_pills` (`[{kind, text, icon}]`, the pills drawn before `❯`), `prompt_collapse` (0 every pill, 1 the database alone, 2 who as an icon; the engine version never collapses), `prompt_columns` (the columns measured), `colour_results` (whether results are coloured by type), input, running, the transaction summary, the settings changed count, the server pid, the hidden-line count per block, the link fields below and `agent_status`. `prompt` stays the client-native prompt that files get |
| `terminal_settings` | terminal?, open? | Lists the terminal's settings (`setting_list`). With `open: true` it opens the settings sheet | Settings with their group, value, default and changed flag |
| `press` | keys (e.g. `"ctrl-c"`, `"escape"`, `"cmd-k"`, `"ctrl-\`"`, `"up"`, `"tab"`, `"ctrl-r"`) | Dispatches the keystrokes to the focused element, as the keyboard would (each key down, then up: a focused button is pressed by Enter or Space) | `handled` (one bool per key), and `keys`: for each key, `{handled, contexts, bindings}`. `contexts` is the focused key-context stack; `bindings` lists the bindings it resolved to, in dispatch order |
| `dispatch_action` | name (e.g. `"jnana::OpenPalette"`) | Builds the action by name and dispatches it on the window | — |
| `wait_idle` | terminal? or query?, timeout_ms | Returns once the terminal is not running (with `query`: once the query tab neither runs, waits for a connection nor explains) | Whether it timed out |

### Link fields (`terminal_read`, `new_terminal`, `terminal_send`, `app_state` terminal tabs)

These tools tell a terminal's link as it is, the same way the app does (AGENTS.md, "Connection truth"; one set of words from board CS), so a read on a lost session is never "connected":

- `connected`: true only when the link is Open. A lost session still exists, but reads `connected: false` (it was "a session is present" before).
- `link_state`: `open`, `lost`, `reconnecting`, `connecting`, `failed` or `closed`. `reconnecting` is a connect that is a reconnect, decided as the switcher and status bar decide it; a first connect is `connecting`.
- `lost_since_ms`: how long ago the session was lost, while it is lost; null otherwise.
- `state_words`: the shared word for the state: "Session lost", "Not connected", "Can't connect", "Reconnecting…", and so on.
- `state_actions`: the button labels that state offers (for example `["Reconnect"]`, `["Retry"]`; Retry after an Esc stop).
- `stopped_by_user`: true while an open stands stopped by the user's Esc (nothing was sent; Retry opens it again).
- `agent`: the agent on the terminal (or null), always by its registered name, the one the status bar and the pill use ("Qa32Bot"), never the MCP client's program name once it has registered (AGENTS.md, "One agent name": it never names another agent). It stays after the agent's session ended, until that session expires. Before the agent registers there is no registered name, and `agent` falls back to the program's name.
- `agent_program`: the MCP client's program name (for example "Qa32Bot client"), kept only as a secondary field for matching a terminal to its client. Read `agent` for the name.
- `agent_connected`: whether that agent is connected.
- `rolled_back` (`terminal_read` and `terminal_send`): the terminal's own line about a transaction that was rolled back under it, such as with a lost session; null when it shows none.

While an SSH question's card is up, `press`, `click`, `type_text`, `dispatch_action` and `menu_pick` are refused: only the person answers it. `jnana-e2e --group ssh` checks this and what is around it against an SSH server of its own; its `ssh-long-silence` keeps three open changes through 100 s of a silent server.

`jnana-e2e --group hangs` (with `--freeze` and `--wake`) does each thing while the database server is frozen; its `hang-silence` keeps three open changes through 100 s of it.

`agent_status` comes with `terminal_read` and on each connection in `app_state`'s `open[]`. It is the Agent page header as drawn: `title`, `tone` (`working`, `active`, `waiting`, `idle` or `left`; null when none), `ring` and `chip` (the strip's chip text, or null). A lost connection reads tone `idle`, chip "Not connected" and title "{agent} · not connected"; a dropped agent reads tone `left` and chip "Dropped · can resume until …".

## Tools, second slice (every module)

Wherever a `query` argument is optional, the query tab in front is used; it takes the tab id from `app_state` or the tab's title. The tools go through the same entry points as the app's keys, buttons and menus.

### Query tabs

| Tool | Args | Does | Returns |
|---|---|---|---|
| `new_query_tab` | connection?, sql?, run?, mode? | Opens a query tab on the connection with the SQL (as the palette's "Open in new tab"); with `run: true` runs it as `run` does | Tab id and title (or `run`'s reply) |
| `editor_set` | text, cursor? (`{line, col}` 1-based, or `"end"`), query? | Replaces the editor's text as a paste would (undoable; the tab re-reads its statements and autosaves), places the cursor and brings the tab to the front | Statement count, cursor, the statement at the cursor |
| `run` | mode (`statement` ⌘↵, `script` ⌘⇧↵, `explain`, `analyze`, `table` ⌘0), statement? (1-based), query?, wait_ms? | Runs as the key does and waits until the tab is idle (a confirmation dialog leaves it waiting: read it with `ui_read`) | `query_read`, plus `timed_out` |
| `query_read` | query?, rows? (default 50), offset? | Reads the tab | Title, connection, table, sql, cursor, statements, running / waiting_for / explaining, output kind, raw, `outputs` (one receipt per statement: sql, statement, elapsed_ms, body `rows`/`affected`/`error`/`pending`, rows, affected), messages (tone, title, body, sql, note, detail), filters (filters, any, sorts, limit, table_sql), edit (availability, on), and `grid`: columns (name, type, sort, pinned, hidden, shown_at), rows (cells in the server's column order, pending edits, deleted, picked), row_count, fetched_rows, truncated, selected_cell, pending_changes |
| `grid_action` | action, column? (name or index), … , query? | `sort` (desc true/false/null; absent cycles as a header click), `filter` / `exclude` (value; null is NULL), `hide`, `show_all`, `pin`, `unpin`, `unpin_all`, `copy` (format tsv/csv/json/markdown/sql/text, header; to the clipboard), `export` (format csv/json/sql, path; default a temp file; no save dialog), `raw` (on), and edit mode: `edit_on`, `edit_set` (row, column, value; runs at once, uncommitted), `edit_null`, `edit_commit`, `edit_rollback`, `edit_done`, `add_row` (as "Add row"; edit mode), `load_more` (`all` true for "Load all", which asks what it asks), `find` (`text`, as typed into ⌘F), `clear` (the query bar's "Clear all": filters and sort) | `query_read` (copy: the text; export: path, rows, bytes); `query_read` has `find` (open, query, label, current) and each failed output's `error_at` (line, col within its statement, where the server says) |

### Explorer and inspector

| Tool | Args | Does | Returns |
|---|---|---|---|
| `explorer_read` | connection?, schema?, limit? (per schema, default 200) | Reads the catalog and the tree | Catalog state, refreshing, selected and revealed table, each schema with its object count and objects (name, kind, rows, bytes), the tree's drawn rows (label, expanded, selected) and the filter text |
| `explorer_open` | connection?, table (`schema.name` or a name), schema? | Opens or brings forward the table's tab, as a double click in the tree does | Tab id, title, whether it is new |
| `inspector_read` | — | Reads the inspector | Visible, object, from_tab, the tab open, why details can't be read, and the details read so far (parts_read, columns, indexes, constraints, ddl, estimates) |
| `edit_schema` | action, column?, columns?, name?, type?, nullable?, kind?, condition? | Acts on the Edit schema tab in front as its sheets do: `read`, `add_column` (name, type), `change_column` (column; name, type, nullable), `drop_column`, `add_key` (kind primary/unique/index/check), `add_index`, `drop_key` (name), `discard`, `apply` (the ⌘↵ key: the first shows "What runs", the next sends; a question it asks stays for the user) | Title, changes, statements, script, question, blocked, applying, said, reviewed |

### Palette

| Tool | Args | Does | Returns |
|---|---|---|---|
| `palette_open` | scope? (All, Actions, Tabs, Tables, Files, Queries, Help, or a prefix), query?, settle_ms? | Opens the palette (Queries opens Recent queries, ⌘Y; another scope types its prefix), types the query | `palette_read` |
| `palette_read` | — | Reads the open palette | Scope, text, rows (selectable ones with `index`, kind, label, detail, sub, meta, connection, selected), preview (title, connection, place, sql lines, facts, columns, hint), the actions panel's entries when open; `open: false` when closed |
| `palette_pick` | index or label?, action? (`primary` ↵, `secondary` ⌘↵, or an actions panel entry's label) | Moves the selection with ↑↓ and confirms; an action label opens the panel with ⌘K and picks that entry | The row picked, the palette after, the tab in front |

### Preferences and Activity

| Tool | Args | Does | Returns |
|---|---|---|---|
| `preferences_read` | — | Reads the saved preferences | Them as JSON, and any load error |
| `preferences_set` | key (dotted: `row_limit`, `sidebar.group_by`, `terminal.postgres.colour_results`), section?, value | Sets one preference, checked against its type, saves it and applies it as Preferences does (theme, History limits) | The preferences |
| `activity_read` | limit? (default 20), user_only? | Reads the statement log | Entries newest first: seq, at, connection, origin (you/jnana), sql, elapsed_ms, ok, result, lane, pid, engine |

The Result history tab and its `history_read` tool are gone (phase 23): Jnana no longer keeps result sets, and nothing reads them. The run records (when, connection, SQL, outcome) remain in the store and are read by the agents' `recent_runs` and `history_search`.

### Generic

| Tool | Args | Does | Returns |
|---|---|---|---|
| `windows` | none | Lists the open windows: `window` (number) and `title`. `ui_read`, `click`, `type_text`, `menu_read` and `menu_pick` take `window` to act on a window other than the main one | `windows`: [{window, title}] |
| `ui_read` | role?, id?, label?, view?, within?, limit? (default 400), window? | Reads what the window draws from its accessibility tree | Nodes in tree order: ix, depth, `id` (the element id, debug builds), view, role, label, value, placeholder, selected, expanded, toggled, actions, focused |
| `click` | id / label / role / view / within, nth?; or x, y, button?, count?, modifiers? | An element: pressed through the accessibility tree (AppKit's press, which GPUI turns into a click at its centre). A point: mouse move, down and up at window coordinates (logical pixels; a 2x screenshot's pixels / 2) | What was pressed |
| `type_text` | text, secret? | Types into the focused element, a keystroke per character (`\n` is Enter). `secret: true` keeps the text out of the log | Characters typed |
| `menu_read` | — | Reads the open menus (context menus, dropdowns, the editor's drawn menu, the column menu) | Menus, topmost last, with items: index, label, id, selected, checked, disabled |
| `menu_pick` | index or label, menu? | Clicks the item of the topmost menu (or menu n) | What was pressed |
| `screenshot` | path? (.png; default a temp file) | Saves the window at its backing scale (2x on Retina) | Path, scale, logical width and height |

**How the generic tools see the window.** GPUI builds its accessibility tree only while an accessibility client is attached. The first `ui_read`, `click` by element, `menu_*` or `explorer_read` attaches the driver as one: it asks the window's view for its accessibility children through the Objective-C runtime, which is what AccessKit answers by turning GPUI's tree on. From then on every frame builds the tree, and `Window::debug_a11y_tree_json` gives it with each node's element id (debug builds). A press finds the same element through AppKit (by role and label, else its place among its role) and calls `accessibilityPerformPress`. Only elements with an id and a role are in the tree; anything else is clicked by point.

**Reading the tree on Linux.** `ui_read` works once an accessibility client is announced on the session bus. `click` by element still needs macOS; on Linux, click by point.

1. Install `at-spi2-core` and `dbus-x11`.
2. Start a bus for the session and run everything below, the app included, inside it: `dbus-run-session -- bash`.
3. Start the accessibility bus: `/usr/libexec/at-spi-bus-launcher --launch-immediately &`.
4. Turn accessibility on:

   ```sh
   for p in IsEnabled ScreenReaderEnabled; do
     gdbus call --session --dest org.a11y.Bus --object-path /org/a11y/bus \
       --method org.freedesktop.DBus.Properties.Set org.a11y.Status "$p" '<true>'
   done
   ```

5. Start the app in that same shell.

**Screenshots.** GPUI renders a frame to an image only in test builds (`render_to_image` needs `test-support`), so `screenshot` uses macOS `screencapture -l <window number>`, the window as the compositor shows it, at its backing scale. The window number comes from AppKit. It needs Screen Recording permission for the app that started Jnana; without it the picture holds the desktop only.

## Owner

terminal-owner. It owns `crates/app/src/automation/**`, the few lines that wire it in (`main.rs` for `--mcp`, `lib.rs` for starting the server), and any terminal hooks it needs in `crates/terminal`. The orchestrator owns `.mcp.json`.
