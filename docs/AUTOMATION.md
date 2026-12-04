# Automation MCP (debug builds only)

This is a test driver for Jnana, so an agent can operate the running app while the project owner watches the window. It drives Jnana only, through the app's own actions; it never touches the rest of the machine. The first slice covers the terminal.

## Safety

- It is compiled only into debug builds (`#[cfg(debug_assertions)]`). Release builds have no server, no `--mcp` flag and no tools.
- It is off unless the app is started with `JNANA_AUTOMATION=1`.
- It listens on a Unix socket, `<config dir>/automation.sock` (the config dir honours `JNANA_CONFIG_DIR`), mode 0600. A stale socket is replaced at start and removed at quit.
- Every request is logged at info: `automation: <tool> <short args>`. Passwords are never logged.

## Shape

```
Claude Code ──stdio MCP──> jnana --mcp ──Unix socket, JSON lines──> running Jnana (debug, JNANA_AUTOMATION=1)
```

- **The app side** (`crates/app/src/automation/`): a listener thread accepts connections and reads one JSON request per line:
  - request: `{"id": n, "tool": "...", "args": {...}}`
  - reply: `{"id": n, "ok": true, "result": {...}}` or `{"id": n, "ok": false, "error": "..."}`

  Requests reach the UI thread over a channel. A foreground task holds the window handle and runs each request against the workspace, then replies.
- **The bridge** (`jnana --mcp`, branched in `main.rs` before the GPUI app starts): MCP over stdio, JSON-RPC 2.0, protocol `2025-06-18`. It handles `initialize`, `notifications/initialized`, `tools/list`, `tools/call` and `ping`. Each `tools/call` is forwarded to the socket, and the result comes back as one text content item holding JSON (`isError` on failure). It has no dependencies beyond `serde_json`. If the app isn't running or the socket is missing, tools fail with "Jnana isn't running with JNANA_AUTOMATION=1".
- **Registration:** the project's `.mcp.json` has server `jnana`, whose command is `target/debug/jnana --mcp`.

## Tools, first slice (terminal)

Wherever a `terminal` argument is optional, the front terminal is used.

| Tool | Args | Does | Returns |
|---|---|---|---|
| `app_state` | — | Reads the window | Connections (id, name, engine, environment, status), the active connection, and each connection's tabs (id, kind, title, front) |
| `add_connection` | name, engine (`postgres`/`mysql`/`oracle`), host, port, database or service, user, password, environment | Saves a profile as the connection dialog would (password to the keychain) | Its id |
| `connect` | connection | Makes it active and connects; waits until Connected or Failed (timeout 30 s) | Its status |
| `new_terminal` | connection? | The same as ⌃` on that connection; waits for the session to open | Terminal id, title, prompt |
| `focus_terminal` | terminal | Brings the tab to the front and focuses its prompt | — |
| `terminal_type` | text, terminal? | Puts the text in the prompt's input as if typed, without running it | The input now |
| `terminal_send` | text, terminal?, wait_ms? (default 30,000) | Shows the text in the input for a moment (about 400 ms) so a watcher can read it, then submits it the way Enter does. Waits until nothing is running | The new blocks, as `terminal_read` returns them |
| `terminal_read` | terminal?, since_block? | Reads the terminal | Blocks (id, prompt, input, mark, lines with kind and link, statements, elapsed ms, finished, from_settings, and `at`: the user, database, schema and transaction the block ran in), the live prompt, `prompt_pills` (`[{kind, text, icon}]`, the pills drawn before `❯`), `prompt_collapse` (0 every pill, 1 the database alone, 2 who as an icon; the engine version never collapses), `prompt_columns` (the columns measured), `colour_results` (whether results are coloured by type), input, running, the transaction summary, the settings changed count, the server pid, and the hidden-line count per block. `prompt` stays the client-native prompt that files get |
| `terminal_settings` | terminal?, open? | Lists the terminal's settings (`setting_list`). With `open: true` it opens the settings sheet | Settings with their group, value, default and changed flag |
| `press` | keys (e.g. `"ctrl-c"`, `"escape"`, `"cmd-k"`, `"ctrl-\`"`, `"up"`, `"tab"`, `"ctrl-r"`) | Dispatches the keystrokes to the focused element, as the keyboard would | `handled` (one bool per key), and `keys`: for each key, `{handled, contexts, bindings}`. `contexts` is the focused key-context stack; `bindings` lists the bindings it resolved to, in dispatch order |
| `dispatch_action` | name (e.g. `"jnana::OpenPalette"`) | Builds the action by name and dispatches it on the window | — |
| `wait_idle` | terminal?, timeout_ms | Returns once the terminal is not running | Whether it timed out |

Later slices add query tabs, the explorer, the palette contents, clicking elements by id, and window screenshots.

## Owner

terminal-owner. It owns `crates/app/src/automation/**`, the few lines that wire it in (`main.rs` for `--mcp`, `lib.rs` for starting the server), and any terminal hooks it needs in `crates/terminal`. The orchestrator owns `.mcp.json`.
