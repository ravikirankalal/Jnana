# Agents over MCP

AI agents such as Claude Code can use Jnana over MCP in every build. Approved design: the canvas "Jnana phase 8: agents (MCP)".

This is not the debug test driver (docs/AUTOMATION.md), which can click and type anywhere in the window. An agent gets a small set of tools. It works in terminal tabs of its own, which the user can watch, within the access the user gives it.

## For the user

1. Turn on **Preferences › Agents › Let agents connect**. It is off by default; while it's off, Jnana doesn't listen.
2. Connect the client once. For Claude Code:
   ```
   claude mcp add jnana -- /Applications/Jnana.app/Contents/MacOS/jnana --mcp
   ```
   Preferences shows this command with the path of the running Jnana, and a Copy button. Other MCP clients start the same command over stdio.
3. The first time a client connects, Jnana asks:
   - The dialog names the client and the program it really runs from, so you can check that you started it.
   - It lists the access the client will have.
   - Allow it or not. Allowed clients are listed in Preferences, where they can be removed.

### Access by environment

Access is set by each connection's environment:

| Environment | Default |
|---|---|
| Production | No access |
| Staging | Ask before writes |
| Development | Read and write |
| Local | Read and write |
| No environment set | Ask before writes |

What each level means:
- **No access:** agents don't see the connection at all.
- **Read only:** the agent's terminal session is opened read-only, just like a read-only connection's. The server enforces it on PostgreSQL and MySQL; Jnana checks it on Oracle.
- **Ask before writes (issue #85):** reads run at once. Each write the agent runs is first dry-run (rolled back, shown as a block) and waits in its terminal for the user's Run it or Don't run (Esc); on Production, Run it needs the connection's name typed. The agent hears `approved`, `declined` or `no_answer` (after 10 minutes). Saved preferences keep the levels they had.
- **Dry run vs real run:** a dry run is its own block, drawn dashed and grey with ↺, Jnana's added BEGIN/ROLLBACK lines faint ("added by Jnana"), ending "Rolled back. Nothing changed in X." The real run is tagged Ran in green and ends "Ran in X after your OK." (or "and committed."). Each answer stays as a line in the terminal.
- **Production, two steps:** first "Try it first?" (a click: Dry run or Don't run), then "Run it for real on Production?", which needs the connection's name typed and commits in the same step (Run and commit; no Commit bar after) unless a transaction was already open.
- **Every write dry-runs first,** at Read and write too: a write whose dry run fails is not run (`status: dry_run_failed`). Writes that run without a question still show the Ran tag, "· without asking · Read and write here".
- **Always allow (not on Production):** the Real run card off Production offers Always allow. It runs the write and sets that connection to Read and write (`agents.per_connection` in preferences; Preferences › Agents lists these with Reset). Production ignores per-connection overrides.
- **What the user sees before a write (phase 10):** for single-table UPDATE and DELETE the dry run also runs a preview SELECT (up to 50 rows, faint, "added by Jnana") on a hatched block, and the card says "Would update N rows in T: ids…", with Show the rows, Changes ("status paid → on_hold"), Runs as and Commits. Outcome lines give counts ("Changed 4 rows in shop-pg and committed."). The tool results carry `rows_changed`. While a write waits, the Agent page lists it with Don't run / Run it (or Dry run, or "Type its name in the terminal" on Production), the status bar says "{agent} is waiting for your OK on {connection}", and Jnana asks for attention with a system notification. Edit connection has an Agents field to set one connection's level (not on Production); see `docs/PHASE10.md`.
- **Read and write:** writes pass the same gate as the user's own. Production commit confirmations come to the user, never to the agent.
- **Writes that wait for Commit:** off Production, an approved or allowed write on a connection with Confirm commits on stays in an open transaction for the user's Commit bar. `run` and `run_file` then answer with `transaction` (`open`, `writes`, `rows_changed`, `waits_for_user`, and a message), so the agent knows it isn't saved yet and waits rather than sending COMMIT itself. Without Confirm commits, the message tells it to COMMIT or ROLLBACK.

### What the user sees

- **The agent’s tab.** Each agent works in its own terminal tab, named after it ("Claude Code · Terminal 2"), with a bot icon in the accent colour instead of the terminal icon.
  - A strip at the top says whose tab it is, with Stop statement while something runs.
  - Since phase 9 the terminal is shared: the user types at their own prompt in it too (see `docs/PHASE9.md`).
- **The reason.** Every input comes with the agent's reason, which is required. It is shown above the input in the tab, and in Activity next to the SQL.
- **Activity.** The agent's statements are tagged with its name.
- **Refused writes.** A write outside the agent's access is not sent. The block says why; the agent can use `ask_to_run` so the user runs it themselves.
- **Status bar.** It shows "Claude Code connected" with a Disconnect button.
- **After a restart.** Agents' terminals are not restored at the next launch.

## How it works

```
agent ──stdio MCP──> jnana --mcp ──one Unix socket connection, JSON lines──> running Jnana (agent.sock)
```

### The bridge

`jnana --mcp` is in `crates/app/src/agents/bridge.rs`.
- It speaks MCP protocol `2025-06-18` and answers `initialize`, `ping`, `tools/list` and `tools/call`.
- It keeps one connection to `<config dir>/agent.sock` for the session.
- On the first call it sends `{"hello": {"client": "<clientInfo.name>"}}`. The name is shown as a name: "claude-code" reads "Claude Code".
- If Jnana isn't running or agents are off, each tool call answers with how to turn them on.

### The service

The service is in `crates/app/src/agents/mod.rs`. It is started with the window and follows the preference.
- When on, it binds `agent.sock` with mode 0600. When turned off, it removes the socket and disconnects every client.
- It reads the peer's process id from the socket (`SO_PEERCRED` on Linux, `LOCAL_PEERPID` on macOS). If the peer is this Jnana binary (the bridge), the program is its parent; that path is what the dialog and Preferences show (`agents/peer.rs`).
- A client is allowed when its name *and* path match one the user allowed.

### Tools

The tools are in `agents/tools.rs`:

| Tool | Does |
|---|---|
| `list_connections` | The connections the agent may use: name, id, engine, database, environment, access, status |
| `open_terminal` | Opens a terminal tab for the agent on a connection, in front, and waits for its session |
| `run` | `sql` and `reason` are required. Shows the input in the prompt for a moment, runs it as a block that carries the reason, waits (default 120 s), and returns the new blocks. Says when the user is asked to confirm |
| `read_terminal` | The blocks of one of the agent's terminals (after `since_block`) |
| `stop` | Cancels what the agent's terminal runs |
| `recent_runs` | The latest Result history runs on connections the agent may use |

Phase 9 adds `batch`, `list_tabs`, `ask_to_run`, `annotate`, `ask_user`, `history_search` and `bring_to_front` (`agents/collab_tools.rs`; contracts in `docs/PHASE9.md`).

When `ask_user` or `ask_to_run` stops waiting (`status: waiting`), the question or statement stays with the user. Calling the tool again with the same question or SQL waits on that one, or returns what the user did meanwhile, instead of being refused. A different question replaces the unanswered one.

The agent can only use terminals it opened.

### Database layer

- `jnana_db::agents::AgentPrefs` is stored in preferences under `agents`.
- `Connection::open_terminal_for(.., Some(AgentSession))` opens an agent's terminal:
  - Read-only access applies per run (phase 9): `UserSession::set_runner(Runner::Agent)` before the agent's runs. Then `mode()` adds the agent's read-only flag, and the session switches the server to read only (Postgres, MySQL). The user's runs in the same terminal keep their own access.
  - A refusal that is due to the agent's access gets its own message.
- The session's tracer tags Activity entries with an `AgentNote` (name, reason). The reason is set per run with `UserSession::set_agent_reason`.

## Not in this phase

- Per-connection overrides of access.
- Windows (no Unix socket; the module is `cfg(unix)`).
