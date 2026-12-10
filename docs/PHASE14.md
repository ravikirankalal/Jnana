# Phase 14: agents that don't get stuck

Agents drive Jnana over MCP (docs/AGENTS.md, phases 8 to 12). Fresh agents tested every tool on 7 Dec 2026, against Local Postgres and podimpl reads, and kept losing turns in the same places:
- asking the user whether they committed;
- waiting on a dialog with no word back;
- refusals over query names;
- errors they couldn't act on;
- several calls just to learn the schema.

Agents also crowd Jnana: several can share one connection, they lose their terminals on any disconnect or restart, and every new session opens another terminal tab.

This phase removes those dead ends. Agents should be able to do the same work in fewer calls, with no guessing, and never stall without saying why. Each connection should have one agent at a time, which can pick up where it left off in the terminal it already has.

Status: **approved** by the project owner on 8 Dec 2026, decisions 1 to 11 as written. Decision 7 (one agent per connection) and decision 10 (tabs come back with their connection) are the owner's own.

Most of this phase is backend. The canvas covers only the three new visual states: 14a's Commit bar line, 14i/14j's agent strip ("not connected", Release), and 14i's busy line. Preference switches and menu items follow existing patterns and are listed on its entry-points board. These UI changes are drawn first:
- 14a's Commit bar line;
- 14b's waiting line;
- 14i's Release and preference;
- 14j's "not connected" line on a terminal whose agent left;
- 14k's preference and cleanup action;
- 14l's preference and "Close and forget tabs".

The canvas is "Jnana phase 14: agent control", with an entry-points board, per the standing rule. They are built only after approval. Everything else is server-side, in the MCP tools and the bridge.

## What the tests showed (evidence)

| # | What happened | Cost |
|---|---|---|
| E1 | With Confirm commits on, each write ended with `ask_user` "Committed / Rolled back?". Once the user rolled back in the Commit bar but answered "Committed" | An extra round trip per write, and the agent can be told the wrong thing |
| E2 | `open_terminal` sat silent while Jnana waited for the user (agent mode turn-on / allow-client dialog) | The agent can't tell a stall from a slow connect |
| E3 | Restarting Jnana cut off every client. The bridge reconnects on the next call, but the agent isn't told its terminals are gone | Calls fail on stale terminal ids |
| E4 | "name is required" and "2 statements and 1 names" refusals were the commonest errors | A retry per refusal |
| E5 | Only `read_only` (and `transaction_open`) errors carry a code; 34 other refusals are plain sentences | Agents parse English to decide what to do |
| E6 | `dry_run` is refused while a transaction is open, which is exactly when an agent wants a check | The agent must ask the user to end the transaction first |
| E7 | 3 to 6 calls (`search_objects`, `describe` per table) to orient in `shop`, with no way to find a column or follow foreign keys | Slow starts |
| E8 | Terminal ids like `4294967589`; connections with duplicate names (pod2, ORCLPDB1) and one with an empty name | Easy to address the wrong thing |
| E9 | `ask_user` / `ask_to_run` / approvals block for up to 10 minutes; some MCP clients time out sooner | The agent can do nothing else meanwhile (#109 made re-asking resume) |
| E10 | Agents only learn that a statement needs approval or is out of their access by running it | Batches stop partway |
| E11 | Several agents can work on one connection at once: two Claude Code sessions, or this session's test agents next to the NFS session's reader on podimpl | Their transactions, locks and approvals mix on the same database and in the same Activity |
| E12 | After an MCP disconnect or a Jnana restart, an agent can't find its terminals. The Hub keys terminals by the socket's `ClientId`, which is new on every connection, and agents' terminals aren't restored at launch (`restore_ui.rs` skips them) | The agent starts over in a new terminal and loses its context (blocks, names, open transaction) |
| E14 | (RuPay session on pod2, 8 Dec) With Jnana in the background, agent calls took 5 to 22 s for queries History timed at 43 to 63 ms, and the first `open_file` took over 2 minutes. In front, the same calls took under 1 s. Jnana has nothing that keeps macOS App Nap from throttling its timers (no `NSAppSleepDisabled`, no process activity), and the tools poll with `background_executor().timer` | Agents crawl whenever the user works in another app, which is the normal case |
| E15 | (same session) An approved PL/SQL block wrote 15 rows through `execute immediate`. Jnana's open/closed state is guessed from statement text: a raw `commit;` afterwards left the terminal showing "1 write open", and writes inside dynamic SQL aren't counted | The `transaction` field and the Commit bar can be wrong in both directions |
| E13 | Each run opened one terminal, but every new session or reconnect opens another, and the old ones stay open "for the user to read" (`Hub::remove`). There is no way for an agent to close one | Agent tabs pile up in Jnana |

## Decisions (approved by the project owner, 8 Dec)

1. **Names are filled in, not required (14c).** A statement sent without a name gets Jnana's generated one (`named_by: jnana`). A name the agent gives still wins. *Alternative:* keep `name` required.
2. **`wait_transaction` waits 10 minutes by default (14a),** like approvals. It returns `still_open` after that, and the same call resumes.
3. **Long waits stay blocking by default (14b).** `async: true` on `ask_user`, `ask_to_run`, `run` (approval) and `wait_transaction` returns a `request` id at once, and `wait` collects it. *Alternative:* make async the default.
4. **Short terminal handles (14g):** `t1`, `t2`… per client, accepted alongside today's numeric ids and titles. The numeric `id` stays in answers for one release.
5. **MCP resources (14f) are in scope:** the catalog, read only, under `jnana://<connection>/…`.
6. **No new access levels.** Everything here works within the access the user already gives (none, read, ask before writes, read and write).
7. **One agent per connection, by default (14i).** The project owner asked for this on 8 Dec. A preference allows more; it is off by default.
8. **Resume grace of 15 minutes (14i, 14j).** A disconnected agent keeps its hold on the connection and its terminals for 15 minutes, so it can resume. After that, the connection is free for another agent.
9. **Agents reuse terminals (14k).** `open_terminal` returns the agent's existing terminal on that connection. A second terminal needs `new: true`, and at most 2 per agent per connection (a preference).
10. **A connection's tabs come back whenever the connection is reopened (14l), not only at launch.** This applies to every kind of tab: query, file, table, history and terminal tabs, agents' terminals included. The project owner set this on 8 Dec. It reverses phase 8's "agents' terminals are not restored". An agent's terminal comes back as an ordinary tab that only remembers which agent was connected to it. Open transactions still end when a connection closes or Jnana quits, and an agent is told (14j).
11. **Untitled query tabs are kept as drafts (14l).** Their text comes back with the connection, like the scratch tab's. *Alternative:* only saved files come back.

## Parts and owners

Build order:
1. 14d, the error shape the others use.
2. 14m and 14n, which fix bugs agents hit today; 14n also feeds 14a's `wait_transaction`. Then 14l (tabs come back with the connection), then 14j, the agent session that 14i and 14k key on. 14j's restored terminals use 14l.
3. 14i and 14k.
4. 14a, 14b and 14c.
5. 14e and 14h.
6. 14f and 14g.

| Part | Owner | What |
|---|---|---|
| 14a | shell-owner (+ terminal-owner for the Commit bar line) | `wait_transaction` tool; the Commit bar line "{agent} is waiting for your Commit" (canvas first) |
| 14b | shell-owner | Never silent: `needs_user` answers, `async` requests plus `wait`, restart detection in the bridge |
| 14c | shell-owner | Names filled in from `jnana_db::names::generate` |
| 14d | shell-owner | One error shape `{code, message, hint}` across all tools and the bridge |
| 14e | terminal-owner + db-owner | `dry_run` inside an open transaction with a savepoint |
| 14f | shell-owner + db-owner (catalog reads) | `describe` of many objects, `search_columns`, `relations`, MCP resources |
| 14g | shell-owner | Short terminal handles; duplicate and empty connection names flagged |
| 14h | shell-owner + db-owner (`safety::classify`) | `check`: what each statement would need, without running it |
| 14i | shell-owner + db-owner (`AgentPrefs`) | One agent per connection: hold, `connection_busy`, release, the preference |
| 14j | shell-owner + terminal-owner (restore) | Agent sessions that survive MCP disconnects and Jnana restarts: `resume`, restored agent terminals |
| 14k | shell-owner | Fewer terminals: reuse, adopt, a cap, `close_terminal` |
| 14m | shell-owner | Agents at full speed in the background: hold a macOS activity while agents are connected (App Nap) |
| 14n | db-owner (+ terminal-owner for the display) | The transaction state comes from the server, not from statement text |
| 14l | shell-owner + query-owner (drafts) + terminal-owner (blocks) | A connection's tabs come back when it is reopened, in the same run or at launch, all kinds of tab |
| 14o | shell-owner + terminal-owner + query-owner + db-owner (test token) | Transparent agency at blocking confirmations: a run stops at Run anyway, Run it or a typed name, in terminals and file tabs; `user_prompt_open`; `not_run` (5695665, 7e0c4a5, 58283ef, 9c91815, 1630aed) |
| 14p | shell-owner + query-owner | File and table tabs for agents: `run_file` per statement, `release_file`, `wait_transaction { file }`, `explain`/`export` on a file statement, versions for `read_file`/`edit_file`, table tools with pending changes and the Review outcome (3201c65, cfb79b1, 5695665, 9c91815, 1630aed) |
| 14q | db-owner (settings) + shell-owner + terminal-owner + query-owner | Allow / Always allow on run and commit prompts, per agent, connection and kind; the agent's COMMIT under Confirm commits; automatic rollbacks shown and told (canvas "agent-allow"; 06f88dd, 14e9487) |
| 14r | shell-owner + terminal-owner + query-owner | Agent status per session with the step rail, and Release with a confirmation (canvas "agent-status"; 4728020) |

## 14a: the Commit hand-off (E1)

```
wait_transaction { terminal?, wait_ms? = 600000, reason }
→ { status: "committed" | "rolled_back" | "still_open" | "no_transaction",
    writes, rows_changed, ended_by: "user" | "agent" | "jnana" | null,
    hint? }
```

- It reads the terminal session's transaction (`ConnectionRegistry::txn`, as phase 12's `transaction` field does) and waits until it ends.
- Jnana knows how it ended: from the Commit bar, a typed COMMIT/ROLLBACK, the agent's own statement, or a disconnect (`ended_by: jnana`, `rolled_back`).
- `still_open` after `wait_ms`: calling again resumes, with no second step in Activity.
- The `transaction` field that `run` and `run_file` return (phase 12 fix) gains `"next": "wait_transaction"` when `waits_for_user` is true. Its message says to call `wait_transaction` rather than `ask_user`.
- **UI (canvas first):** while an agent waits, the Commit bar shows one line, "{agent} is waiting for your Commit or Roll back", and the status bar reuses phase 10's waiting text. Nothing else changes.

## 14b: never silent (E2, E3, E9)

- **`needs_user`.** Any tool that would wait on a Jnana dialog answers at once:
  ```
  { status: "needs_user", needs: "allow_client" | "agent_mode" | "approval" | "dialog_open", message, retry_after_ms }
  ```
  - This covers agent-mode turn-on in `open_terminal` (`turn_on::ensure`), the allow-client dialog, and a modal dialog in front.
  - The dialog stays up for the user. Calling again picks it up.
  - It returns at once by default. `wait_ms` lets the agent choose to block instead.
- **Requests.** With `async: true`, a waiting tool returns `{ request: "r7", status: "pending" }` at once.
  ```
  wait { request, wait_ms? }   → the tool's normal answer, or { status: "pending" }
  requests {}                  → this client's open requests
  ```
  - Requests live in the agents hub. They end when the client disconnects.
- **Restarts.**
  - When the bridge's socket breaks, it reconnects and resumes the agent's session (14j).
  - The first answer after that carries `"resumed": {…}` with what survived.
  - The bridge retries the call once after reconnecting, only for reads (`list_connections`, `list_tabs`, catalog tools). It never retries a statement.

## 14c: names filled in (E4)

- `run`, `batch` steps, `ask_to_run`, `explain`, `dry_run`, `open_file`, `edit_file` and `run_file` accept a missing or short `name` list.
- Each unnamed statement gets `jnana_db::names::generate(sql, engine)`, written as the usual `-- jnana:` line.
  - Commands stay unnamed, as today.
  - A statement `generate` can't name gets "Query N".
- Answers list each block's `name` and `named_by` (`agent` or `jnana`), so the agent can rename later with the existing rename path.
- The schema keeps `name` in `properties`, but no longer in `required`. The `tools.rs` schema test changes accordingly.
- **Count mismatch:** given names apply in order; the rest are generated. Extra names are an error (`code: names_extra`).

## 14d: one error shape (E5)

Every refusal is `{ "code", "message", "hint"? }`, as the JSON text of the MCP error result. `code` comes from one enum in `agents/errors.rs`. The list:

| Code | When |
|---|---|
| `no_access` | Connection hidden, no access, or not one agents may use |
| `read_only` | A write your access doesn't allow this way: read access, or `run_file` under Ask before writes (hint: use `run`) |
| `needs_user` | The user must answer something first: an earlier write or ask still waiting (14b adds `status: needs_user` results) |
| `transaction_open` | A tool that can't run inside an open transaction |
| `no_terminal` | No terminal open, or the handle is unknown |
| `no_file` | No file open, or the handle is unknown |
| `not_yours` | Someone else's terminal or file where yours is needed |
| `bad_args` | Missing or invalid argument; `hint` is `argument: <name>` |
| `names_extra` | More names than statements (14c) |
| `declined` | The user said Don't run, didn't turn on agent mode, or didn't allow the client |
| `timeout` | A run or load passed its wait |
| `busy` | Your own terminal or file is still running |
| `connection_busy` | Another agent holds the connection (14i) |
| `too_many_terminals` | Past the terminal cap (14k) |
| `no_session` | Unknown, expired or foreign agent session (14j) |
| `db_error` | The server or catalog refused; `message` is the server's words |
| `disconnected` | The connection, session or bridge link is gone (hint: call again to reconnect) |
| `jnana_gone` | The window or app is gone, or Jnana isn't running or agents are off |
| `internal` | A bug; `message` says what |

- **Built (shell-owner, 8 Dec):** `agents/errors.rs` (`Code`, `AgentError`, `err(..).hint(..)`), with `Res = Result<Value, AgentError>`. There is no conversion from plain strings, so every refusal must choose a code.
- **On the socket** the error stays a string (its JSON text), so older bridges pass it through. The bridge reads plain text from an older Jnana as `internal`, and returns `isError: true` with the shape as its text.
- **Outcomes aren't errors.** A block's `error` object in `run` and `read_terminal` results (`"code": "refused" | "error"`) is a statement outcome, not a tool error, and keeps its own words. `batch` step errors are the shape as an object.
- **Tests:** one test per module walks its argument checks through pure helpers. Most refusal paths need the app, so there's no single walker.
- The bridge's own errors (`bridge::not_running()`, a broken link) use the same shape.

## 14e: dry run inside a transaction (E6)

- With a transaction open, `dry_run` wraps the statement in `jnana_db::savepoint_wrap` (`SAVEPOINT jnana_dry` … `ROLLBACK TO SAVEPOINT jnana_dry`), then `savepoint_release` (`RELEASE SAVEPOINT jnana_dry` on PostgreSQL and MySQL/MariaDB; nothing on Oracle), instead of `BEGIN … ROLLBACK`.
  - Each is sent as its own statement, and the lines are drawn faint ("added by Jnana"), as now.
  - The undo is sent even when the statement fails, which on PostgreSQL also clears the aborted state.
- **Refused inside an open transaction** (`code: transaction_open`, with a hint saying why):
  - statements that commit implicitly (`jnana_db::commits_implicitly`). On Oracle that is DDL and ANALYZE. On MySQL/MariaDB it is DDL, LOCK/UNLOCK TABLES, BEGIN/START TRANSACTION, `SET autocommit = 1`, FLUSH, RESET and table maintenance;
  - transaction control (COMMIT, ROLLBACK, SAVEPOINT);
  - on PostgreSQL, statements that can't run in a transaction (VACUUM, `CREATE INDEX CONCURRENTLY`; `safety::outside_transaction_verb`). Other PostgreSQL DDL runs under the savepoint.
- **Counts:** the session snapshots the transaction's `writes` and `rows_changed` at each SAVEPOINT and restores them on `ROLLBACK TO`, so a dry run never changes the `transaction` totals (db-owner).
- The preview SELECT (phase 10) runs inside the same savepoint.
- Tests: live tests per engine prove that rows changed under the savepoint are back and the outer transaction's earlier writes are untouched.

## 14f: knowing the schema in one call (E7)

- `describe { objects: [..] }` takes up to 20 objects (the single `object` still works) and returns them in one answer.
- `search_columns { query, types? }` returns columns whose name has every word, with their table and type, at most 100. Examples: "customer id", or `types: ["jsonb"]`.
- `relations { object, depth? = 1 }` returns what the object references and what references it (foreign keys), as `{from, columns, to, columns, on_delete}` edges.
- **MCP resources:**
  - `jnana://<connection>/schema` lists tables and views.
  - `jnana://<connection>/table/<schema.name>` is the same as `describe`.

  They are read only, follow the agent's access, and the bridge answers `resources/list` and `resources/read`.
- Catalog reads reuse the explorer's cache (`DbObject` lists) and `jnana_db` catalog queries. No SQL shows in the agent's terminal, as with `describe` today.

## 14g: handles and names (E8)

- Terminals and files get per-client handles, `t1`, `t2`… and `f1`, `f2`…, in the order the client opened them.
  - Every tool that takes `terminal` or `file` accepts a handle, an id or a title.
  - Answers carry `handle`.
- `list_connections` adds:
  - `duplicate_name: true` when another visible connection has the same display name;
  - `name_empty: true`, with the display name falling back to `user@host/db`.

  The description tells agents to pass `id` when either is set. Resolving by an ambiguous name is refused (`code: bad_args`, hint lists the ids).

## 14h: `check` (E10)

```
check { sql, connection | terminal }
→ { statements: [ { sql, kind: "read" | "write" | "ddl" | "command" | "transaction",
                    allowed: bool, needs: "nothing" | "approval" | "typed_name" | "ask_to_run",
                    name, named_by, why? } ] }
```

- Nothing runs. It uses `jnana_db::check_kind` (built on `safety::classify`; unknown statements count as writes), the agent's access (`AgentPrefs::access_to`), Confirm commits and Production rules, and 14c's naming.
- `batch` runs `check` over its steps first and refuses up front (with the per-step reasons) instead of stopping partway, unless `stop_on_error` is false.

## 14j: agent sessions that survive (E12)

**The agent session.** Today an agent is its socket (`ClientId`), which is new on every connection. 14j gives each agent a session that outlives the socket.
- **Issue.** Jnana issues `session` (a random token, like `as_7f3k…`) on the first call. It is returned in the `hello` answer and in `open_terminal`. It is bound to the client's name and program path, as allowed clients are.
- **Ownership.** The Hub keys terminals, files, requests and holds (14i) by session, not by socket.
- **State.** Sessions are kept in Jnana's state (`agents/sessions.json`) with their terminals and files, so they survive a restart. They expire after the grace (decision 8) once no socket is attached. An expired session's terminals become the user's, as today.

**Resuming.**

| Case | How the agent gets back |
|---|---|
| Socket breaks or Jnana restarts; the bridge process lives | The bridge keeps the token and sends it with its `hello` on reconnect. The session resumes with no call from the agent. The next answer carries `resumed` |
| MCP disconnect (new bridge, the agent kept the token in its context) | `resume { session }`. A wrong client name or program, or an expired token, is refused (`code: no_session`) |
| The agent lost the token | `list_tabs { resumable: true }` lists sessions of the same client name and program that no socket holds, with their terminals and files. Then `resume { session }`. A session another connected agent holds is never offered |

`resume` (and `resumed`) answers:
```
{ session,
  terminals: [ { handle, title, connection, blocks, last_block: {name, sql, status},
                 running, transaction: {open, writes} | null, transaction_lost?: {writes} } ],
  files: [ { handle, path, connection, unsaved } ],
  requests: [ … open 14b requests … ],
  notes: [ "Jnana restarted at 16:49 IST: the open transaction in t1 (2 writes) was rolled back" ] }
```

**Agent terminals come back as ordinary tabs (14l).** There is no separate restore path for agents.
- A terminal is saved and reopened with its connection like any other tab. The one agent-specific thing it remembers is which agent was connected to it: the agent's name and session.
- When that agent resumes (by token, or through `list_tabs { resumable: true }`), it gets the terminal back as its own.
- Until then, the terminal shows who last worked in it ("Claude Code · not connected") and the user can use it as usual. After the grace (decision 8), it simply stays the user's.
- The database session opens on first use. Open transactions can't survive a close or a restart: the terminal shows "Rolled back when the connection closed" (or "when Jnana quit"), and the agent's next answer reports `transaction_lost`.

## 14i: one agent per connection (E11)

- **The hold.** An agent session holds a connection from its first `open_terminal` or `open_file` on it. With the preference on (default), another agent session is refused there:
  ```
  { code: "connection_busy", message: "Claude Code (another session) is working on Local Postgres since 16:52 IST", hint: "ask the user to release it, or wait" }
  ```
  `list_connections` shows `busy_by: {agent, since}` and `held_by_you`.
- **What counts as an agent** is a session (14j), not a client name: two Claude Code sessions are two agents.
- **Not affected:**
  - the user's own work;
  - agent mode on the user's terminals, where an agent runs there only if it holds the connection;
  - other connections.
- **Release.** The hold ends when any of these happens:
  - the agent closes its last terminal and file on the connection (`close_terminal`, 14k);
  - the user clicks Release on the agent strip or the Agent page;
  - the session expires (decision 8);
  - the user turns agents off.

  A disconnected agent within its grace still holds the connection, so it can resume (14j).
- **Preference.** Preferences › Agents › "One agent per connection" (on) is stored as `AgentPrefs.one_per_connection` (default true, db-owner). There's no per-connection setting for now; the field leaves room for one later.
- **UI (canvas first):** the Release action, the "busy" line in Activity when an agent is refused, and the Preferences switch.

## 14k: fewer terminals (E13)

- **Reuse first.** `open_terminal { connection }` returns the agent session's existing terminal on that connection (`reused: true`), brought to the front, instead of opening another.
- **Adopt, don't add.** With no terminal of its own there, the agent can adopt one instead of opening a new tab. It can adopt a terminal its expired or resumable session left on that connection (same client name and program, not held by a connected agent). The answer says `adopted: true` and gives the terminal's last blocks.
- **More only on purpose.** `open_terminal { new: true }` opens a second terminal, for example to run something long while reading in the other. It is capped by `AgentPrefs.max_terminals_per_connection` (default 2). Past the cap the answer is:
  ```
  { code: "too_many_terminals", hint: "reuse t1 or t2, or close_terminal one" }
  ```
- **`close_terminal { terminal }`** closes one of the agent's terminals. It is refused while that terminal has a running statement or an open transaction (`code: transaction_open`), unless `force` is true. On a user's Production connection, `force` is never honoured.
- **The bridge instructions** tell agents: reuse your terminal, open a second only for parallel work, and close what you no longer need when done.
- **The user's side:** the Agent page gets "Close finished agent terminals". It closes terminals whose session has expired and that have no running statement (canvas first).
- **Counting:** `list_tabs` shows each terminal's `handle`, `session` (yours or not) and `idle_for`, so an agent can see what it has before opening more.

## 14m: agents at full speed in the background (E14)

- While at least one agent client is connected, or a tool call is running, Jnana holds a macOS activity:
  - `NSProcessInfo.beginActivityWithOptions` with `NSActivityUserInitiatedAllowingIdleSystemSleep` and reason "Agents are working in Jnana";
  - ended with `endActivity` when the last client leaves.

  This stops App Nap from throttling the agents' timers and sockets, while the Mac can still sleep when idle. It is `cfg(target_os = "macos")`; other platforms do nothing.
- Every connect and disconnect in the hub (`agents/mod.rs`) recounts the clients, so the activity follows the hub. The bridge process is short-lived and needs nothing.
- **Confirm the cause first:**
  1. With the app in the background and the activity off, time `run` of `select 1` and see the slowness.
  2. Turn it on and time it again.

  Record both timings in this section.
- Don't set `NSAppSleepDisabled` in `Info.plist`: that would keep Jnana awake always, not only while agents work.
- **Tests:** a unit test that the activity guard follows the client count (begin at 1, end at 0) through a fake.

## 14n: the transaction state comes from the server (E15)

**Today** "is a transaction open, and how many writes" is inferred from each statement's class (`session.rs`). It is wrong when:
- PL/SQL or a procedure writes through dynamic SQL;
- a raw COMMIT or ROLLBACK is sent in a form the parser doesn't read;
- a statement fails partway.

**From now on**, after every statement in a session (user, agent or file), the session asks the server whether a transaction is open, with one cheap query per engine on the same connection:
- **Oracle:** `SELECT DBMS_TRANSACTION.LOCAL_TRANSACTION_ID FROM dual` (null means none);
- **PostgreSQL:** `SELECT pg_current_xact_id_if_assigned()` (13+; `txid_current_if_assigned()` before that);
- **MySQL/MariaDB:** `SELECT COUNT(*) FROM information_schema.innodb_trx WHERE trx_mysql_thread_id = CONNECTION_ID()`. (Superseded: MariaDB uses `@@in_transaction`, and MySQL proper has no server check; see "Landed after the first build".)

**How the answer is used:**
- **The server's answer wins** for open versus closed:
  - Open with no writes counted means writes the parser couldn't see (dynamic SQL). The count shows "writes not counted" instead of 0, and `transaction.writes` is null with `uncounted: true`.
  - Closed with writes counted means the transaction ended on the server (a raw COMMIT), so the counts clear.
- **Cost:** it is skipped when the statement was a plain read outside a transaction and the state was already closed, so ordinary SELECTs pay nothing. It runs as an internal statement and never shows in History or Activity.
- **Approvals:** a PL/SQL block that isn't provably read-only stays a write, as today. Its approval card and the `transaction` answer then use the server's state, so a block that wrote through `execute immediate` shows as an open transaction waiting for Commit.
- **The terminal** (terminal-owner) shows "1 transaction open · writes not counted" when `uncounted`.
- **Tests:**
  - unit tests on the merge rules (server open or closed against counted writes);
  - live tests per engine: dynamic-SQL writes in a block show as open, and a raw `commit;` shows as closed.

## 14l: tabs come back with their connection

**Today:**
- At launch, Jnana brings back each open connection's file, table, terminal (with its blocks) and history tabs (`restore_ui.rs`, `SavedTab`).
- Closing a connection drops all its tabs (`Workspace::close_connection`), so reopening it in the same run starts with an empty scratch tab.
- Agents' terminals and untitled query tabs are never saved.

**From this phase, a connection's tabs belong to the connection:**
- **Closing remembers.** Closing a connection saves its tab list (the same `SavedConnection` as at launch) into a per-connection store, `restore::remembered`. It is kept in the session file, so it also survives a quit.
- **Reopening restores.** Opening the connection again brings its tabs back in their order, with the front tab in front, exactly as launch restore does. This applies however it's opened: the sidebar, ⌘K, ⌘N recent, or an agent's `open_terminal`.
  - Tables read the server when shown.
  - Terminals bring back their blocks.
  - The connection connects on first use, and a Production connection waits for its Connect click.
- **Every kind of tab:**

  | Tab | What comes back |
  |---|---|
  | File | The file, if it still exists |
  | Scratch | Its text (as now) |
  | Untitled query | Its text, kept as a draft file (decision 11, query-owner) |
  | Table | The table, its filters and sort |
  | History | The query it shows |
  | Terminal, the user's or an agent's | Its blocks and title, and which agent was connected to it (name and session), so that agent can take it back (14j) |

- **One store for both paths.** Launch restore and reopen use the same saved list and the same `restore_session` code, so they can't drift apart.
- **Not affected:**
  - Disconnect (the session ends, the tabs stay) behaves as now.
  - Closing a single tab still closes it.
  - Deleting a connection forgets its tabs.
- **Open transactions:** closing still asks first (Commit, Roll back or Cancel), as now. A terminal that had one shows "Rolled back when the connection closed" when it comes back.
- **A fresh start:** Preferences › General › "Reopen a connection's tabs" (on) turns it off. The connection tab's right-click menu gets "Close and forget tabs" under Close connection (`connection_tab_menu`; canvas board EntryPoints).

## Entry points

There's no new shortcut or menu. Agents reach everything through MCP tools. The user sees:
- **14a:** the Commit bar line and the status bar text (canvas board CommitWait).
- **14b:** the existing dialogs (unchanged), and Activity steps for `needs_user` answers ("Waiting for you to turn on agent mode").
- **14i:**
  - Preferences › Agents › "One agent per connection";
  - Release on the agent strip and on the Agent page;
  - the busy line in Activity.
- **14j:** a reopened terminal names the agent that was connected to it ("Claude Code · not connected") until that agent takes it back.
- **14k:**
  - Preferences › Agents › "Terminals per agent per connection";
  - Agent page › "Close finished agent terminals".
- **14l:**
  - Every way of opening a connection reopens its tabs: the sidebar, ⌘K, ⌘N recent, and an agent's `open_terminal`.
  - Preferences › General › "Reopen a connection's tabs";
  - the connection tab's right-click menu › "Close and forget tabs".
- **Unchanged:** Preferences › Agents, Edit connection › Agents, the agent strip in the terminal.
- **Docs:** `docs/AGENTS.md` (tools table, error codes) and the bridge's `instructions` text (`bridge.rs`).

The entry-points board on the canvas lists these and confirms no shortcut clashes.

## Tests

Unit and headless tests are written with the code. They run together in the QA phase.
- **app:**
  - error codes per refusal path;
  - `needs_user` mapping;
  - request lifecycle (`wait`, disconnect);
  - name filling and mismatch;
  - handle resolution;
  - `check` per access and environment;
  - sessions: issue, resume, a wrong client refused, expiry;
  - holds: a second session refused, released by close, user and expiry, the preference off;
  - `open_terminal` reuse and adopt, the cap, `close_terminal` refusals;
  - the write path end to end (RuPay session, 8 Dec): an ask_writes DML `run` with one and with two statements reaches the approval card with one name per statement, and the preview SELECT is never named. Today's test checks `dry_run_args` alone; the bug was fixed in #108.
- **app UI (headless):**
  - Close a connection with one tab of each kind, reopen it: the same tabs in the same order, the front tab in front, terminals with their blocks, an untitled tab's text.
  - The same after a quit and relaunch.
  - Agent terminals keep their session.
  - "Rolled back when the connection closed" is shown.
  - With the preference off, the connection reopens empty.
  - "Close and forget tabs" forgets them.
- **terminal:** savepoint wrap text per engine; the Commit bar waiting state.
- **db, live:** savepoint dry run on Postgres, MariaDB and Oracle (`dev/` seeds); DDL refusal on Oracle and MySQL.
- **Acceptance:** a fresh agent (`claude -p` with only the jnana tools, as on 7 Dec) runs a script on Local Postgres covering E1 to E10. It passes when:
- there's no `ask_user` for commits, no silent wait and no name refusal;
- every error has a code, and orientation takes one call;
- a second agent on the same connection is refused;
- after killing the bridge and restarting Jnana, the agent resumes into the same terminal;
- calling `open_terminal` twice leaves one terminal.

## Docs

`docs/AGENTS.md`: tools, codes, async requests and handles. `docs/HLD.html`: the agents section (requests, error contract, savepoint dry run). Both are updated in the same branch as the code.

## Status

The plan and decisions 1 to 11 were approved on 8 Dec. The canvas "Jnana phase 14: agent control" (https://claude.ai/artifact/VLrpJ3vETnvCHpwYg5hUHe; source in `docs/prototype/phase14/project/`) was approved the same day. Built, with 14o and 14p added after the first build (9 Dec, commits 3201c65 to 5695665: the confirmation stop, file and table tab fixes, no osascript, ask-once, the Activity follow, the busy holder's `frees_at`), then 14q and 14r (canvases "agent-allow", RreaKLfSCto8swir2sYe2Q, and "agent-status", 5dVkFSeSWfZmD2Hox6oUke, both approved; sources in `docs/prototype/agent-allow` and `docs/prototype/agent-status`). The live retests are done on Postgres, Oracle and MariaDB (10 Dec). Open: a visible Jnana credit on the COMMIT block (needs a mockup), the card split before a questioned statement (the user is undecided), the quit-guard dialog's placement (no mockup yet); QA is pending.

### Canvas decisions (approved with the canvas, 8 Dec)

1. **Release while the agent is disconnected.** The not-connected strip shows Release during the grace. After the grace, the strip keeps the agent's name and Release goes.
2. **What Release does.** The agent session loses its hold on the connection. Its terminals stay open as the user's. If the agent comes back, it can take a terminal back only if the connection is free.
3. **Status bar while an agent waits on a transaction:** "{agent} is waiting for your Commit on {connection}". Phase 10's "waiting for your OK" stays for approvals.
4. **Release vs Disconnect.** Release's tooltip is "Frees {connection} for another agent". Disconnect in the status bar pill still cuts the client off.
5. **"Close finished agent terminals"** sits in the Agent page header, under the status, and only when such terminals exist ("2 agent terminals are finished").

### Decided while building

- **14d (8 Dec).** The code list grew to 19 (`busy`, `db_error` and `no_file` were added). `Res` is typed, with no conversion from plain strings.
- **14e (8 Dec).** The refusals are per engine (`commits_implicitly`, transaction control, PostgreSQL's outside-transaction statements). The session rewinds its counts on `ROLLBACK TO SAVEPOINT`, and `ROLLBACK WORK/TRANSACTION TO` no longer ends the transaction.
- **14l, terminal (8 Dec).**
  - `jnana_terminal::{LastAgent, RolledBackWhen}`, `TerminalEvent::AgentReleased`, `TerminalTab::{last_agent, set_last_agent, release_agent, note_rolled_back, open_writes, set_agent_holds}`.
  - The agent-left and reopened states are the same "not connected" strip.
  - Agent terminals' blocks are saved now.
  - The rolled-back line adds "(N writes)".
- **For 14i:** the app calls `set_agent_holds(false)` after the grace, or when "One agent per connection" is off, so Release only shows while there is a hold.
- **For 14i and 14j:** an agent terminal's database session is tagged for the agent when it opens (`open_terminal_for`).
  - After Release, the tag stays. That's harmless: it only governs the agent's own runs.
  - When an agent takes back a reopened terminal whose session the user already opened, the session must be re-tagged: 14j reopens it, or db-owner adds a re-tag.
  - Done in 84431ab: the terminal reopens the session for the agent before its run, or refuses the run while the user's transaction is open.
- **14i and 14k, as built:**
  - `list_tabs`: `idle_for` is in seconds (0 while running, null if nothing ran yet), and `handle` is the terminal's title until 14g adds short handles.
  - A Release forgets the terminal from the agent's session. The agent can adopt it later only if the connection is free and the terminal still remembers that agent.
  - `transaction_lost` comes again on a later resume while the rolled-back note is still on the tab.
  - Holds are saved with the session, so they survive a disconnect within the grace, and a restart.
- **Issue #111 is in Phase 14 (8 Dec, the project owner):** after an UPDATE in a query tab, the Commit / Rollback bar doesn't show, mostly while an agent's banner is in the tab. Fixed by query-owner, with a test for counted and uncounted writes.
- **Handles (14g, as built).**
  - Handles (`t1`, `f1`) are per agent session. They are not saved across a Jnana restart, and `resume` renumbers tabs that moved after the session's own.
  - A user's tab gets a handle the first time the agent is shown it (`list_tabs`).
  - The numeric `id` stays in answers for one release.
- **`check` (14h, as built).**
  - A refusal gives `code` (`no_access`, `read_only`, `transaction_open`) and `needs: ask_to_run`.
  - SET, SHOW and transaction control are allowed and give `nothing`.
  - On Production, `needs` is `nothing` for Read and write and `typed_name` for Ask before writes.
  - The batch look-ahead covers `run` steps only.
- **Catalog tools (14f, as built).**
  - `search_columns` takes `schema`: the terminal's current schema by default, `"*"` for all. `relations` reads every schema.
  - MCP resources list only connected connections, and refuse a disconnected one with `disconnected`.
  - An unnamed connection shows as `user@host/db` (`name_empty: true`).
  - The bulk catalog reads (`all_columns`, `foreign_keys`) go through MetaTicket, so they queue behind the user's own metadata reads. Oracle before 23ai gives no column defaults in bulk.
- **Known gaps (14j, 14e).**
  - A resumed file doesn't get its agent strip set again.
  - A dismissed Run anyway leaves the dry-run savepoint set, with nothing run inside it. It's released with the transaction.
- **Always allow this agent (added 9 Dec; the project owner approved the canvas boards AllowAsk, AllowProd, PrefsAgents, AlwaysOn and EntryPointsAlways with these defaults).**
  - The agent-mode dialog has a checkbox "Always allow {agent}". It covers every connection the agent can see except Production, across restarts, for that client name and program. Each connection keeps its access level.
  - Production always asks. There the box is disabled, or replaced by a line when the agent is already always allowed elsewhere.
  - Connections with no environment set are covered.
  - If the user turns agent mode off on a connection, it stays off there until Jnana quits, and the agent gets the dialog on it.
  - Preferences › Agents has an Always allow switch per allowed client, which can also turn it on. Turning it off doesn't end agent mode where it is already on. Removing the client ends it.
  - When it applies, an Activity line says "{agent} is always allowed · Agent mode turned on without asking".
  - Stored as `AllowedClient.always_allow`.
- **Agent-mode dialog redesign (approved 9 Dec; canvas boards AllowAsk, AllowProd and their dark versions, v11).**
  - The title shows the environment word in the tab bar's colours.
  - The agent's reason appears under the title, in the agent's voice ("{agent} says “…”").
  - The paragraph becomes three facts: access level, "You can watch it", and duration.
  - On Production there is no checkbox, only a line.
  - The primary button reads "Turn on and always allow" while the box is ticked.
  - Esc = Not now and ↵ = the primary; both answer the agent.
  - The Read and write access line: "Each write is dry-run first and runs only if the dry run works; PL/SQL blocks, DO blocks and procedure calls always ask you."
- **Finding the terminal, option A (approved 9 Dec; canvas "Jnana: finding the terminal").**
  - A ghost terminal button sits right of + in the tab bar, with the tooltip "New terminal ⌃`". It stays next to +, so the tabs overflow first.
  - The empty state gets a second button, "New terminal ⌃`".
  - Keyboard shortcuts lists New terminal.
  - ⌃` with no connection open opens ⌘K on the connection list; the connection picked there opens with a terminal.
- **Landed after the first build (9 Dec, commits 89612ce to 8bfd044).**
  - **Transaction check.** MariaDB's server check is now `@@in_transaction`: no PROCESS privilege, and no "wrote" signal (open or not only). MySQL proper has no server check. Warnings are read before any follow-up query. This replaces the `innodb_trx` plan in 14n.
  - **Terminal open.** The lock is held only briefly, every step after login has a timeout, and a cancelled open leaks no session. The terminal fails a connect after 25 s with its reason and a Retry. `open_terminal` reconnects and waits, and says `connected: true` only when the session is ready.
  - **The gate.** TRUNCATE is an unbounded write on every engine (confirm). A statement that commits by itself asks while a transaction is open, whatever Confirm commits says. `check` follows the gate, so it reports the question the run asks.
  - **Oracle.** `::` is no bind. A bind left unbound fails at once with ORA-01008. Timestamps show the column's precision (FF by default). `check` notes that '' is NULL.
  - **Positions and what was sent.** `DbError.position` (PostgreSQL), and agents' `error.position`. `StatementResult.sent` and the block's `ran_as` keep the SQL Jnana actually sent when it rewrote a statement.
  - **Agent answers.**
    - Dry runs keep a PL/SQL `/` line, and a dry run that ran fewer statements than the input holds is `dry_run_failed`.
    - `status: incomplete` for an input with no terminator.
    - `access_changed` after Always allow on an approval card.
    - `writes_lost` with `next: ROLLBACK` on an aborted transaction; a read-only transaction needs no user.
    - `stop` says what it stopped, a cancelled block says `cancelled_by`, and a running block carries `elapsed_ms`.
  - **UI.**
    - The Activity list follows new entries from the bottom.
    - ⌘K and Activity's Open put a query that no tab holds into the connection's scratch file, unrun.
    - Engine marks are in the brand colour per theme (canvas option A; colours in `jnana_ui::engine_color`).
  - **Docs.** `docs/archive/` now holds old screenshots (history only; see its README). Current shots are in `docs/screenshots/showcase/`.
- **Transparent agency at blocking confirmations, 14o (9 Dec; 5695665, 7e0c4a5, 58283ef).** Run anyway, the approval card's Run it and Production's typed name each block Jnana's window, and the user decides, never the agent.
  - **The run stops there.**
    - It stops at the statement Jnana asks about and answers `needs_user` with its request; `wait` collects the answer.
    - The statements after it do not run, whichever way the user answers. They come back as `not_run`, and run only if the agent calls again.
    - The outcome has `confirmation {statement, answer}` (`answer` is `none`, `esc` or `run_anyway`) and a `status`: `declined` (Esc), `no_answer`, or the statement's own outcome after Run anyway (`confirmed` or `failed`).
  - **The terminal says the same.** A muted line reads "N statements after it not run." (a gate stop with no question keeps "Stopped; the rest of the input was not run…"). This holds for the user's own typed scripts too. The one exception: Run anyway on a dry-run block still runs its own ROLLBACK, so a dry run can't leave changes behind. The terminal's API is `pending_confirm` and `confirm_answer`; the app reads them instead of parsing lines.
  - **`user_prompt_open` (the 20th error code).** While a prompt is open, every tool that acts in the window (run, run_file, edit_file, open_file, save_file, release_file, the table tools, export, explain, dry_run, open/close_terminal, ask_user, ask_to_run, annotate, bring_to_front, click, show_as, batch) is refused with `prompt {kind, where, statement, request}`, the `request` to collect and a `next`. The request's own run is exempt. Reads that don't touch the window (`read_file`, `read_terminal`, `list_tabs`, `describe`, `wait`, `stop`, `requests`) still answer. A `batch` ends at a step that waits for the user.
  - **Tests.** `ConfirmToken::for_test` and `Gated::confirm_for_test` (db, `test-support`) let the end-to-end confirmation tests answer a prompt without the window.
- **File and table tabs, 14p (9 Dec; 3201c65, cfb79b1, 5695665).**
  - **`run_file`** runs a file's statements one by one and reports each in `statements` (name, status, rows or `rows_changed`, message, `elapsed_ms`, the first 50 rows as TSV, and `error` with sqlstate and position), then Messages, naming and `transaction`. It stops at the first statement Jnana asks about, as above (`confirmation {statement, sql, answer}`, `not_run`). A file can't be dry-run, so a write asks for Run it on the approval card in the agent's terminal, even on read_write. `check` takes `file`; `wait_transaction { file }` follows the file's transaction; `release_file` gives a tab back to the user; `list_tabs` says each tab's `kind`; `edit_file` refuses an insert under an unterminated statement.
  - **Table tools.** `table_query` is refused with `unsaved_changes` while the grid has edits, and the tab itself asks "Discard N unsaved changes?" (Discard, or Keep editing, the default) before re-querying; `agent_query` refuses outright. `table_read` shows the SQL, the unsaved changes (old and new value), each column's type, the keys and NOT NULL flags, the paging fields (`returned`, `shown`, `more_in_tab`, `next_offset`, `limit_reached`, `more_on_server`) and `last_review`. `table_edit` refuses NULL in a NOT NULL column ("email is NOT NULL"). `table_review` with `wait_ms` answers how the Review ended: `applied`, `discarded` or `cancelled`, in `review {outcome, at, rows_written}`; without a wait it answers `reviewing`.
  - **Agent page.** Activity follows file runs as it follows terminal ones.
- **Answers after a stop (5c9db8d, f5c246e).** `stop` returns the error and `cancelled_by`. `wait` returns a stopped run's final answer, and a collected request that still runs says `still_running` (not `timed_out`, which was the run's own wait). Every write answer has `transaction`.
- **Approvals end with their terminal (25e47af, 8a5adfb, 5925e9f).** A pending approval is cancelled when its terminal closes or stops, agent mode ends, or the agent disconnects, and the terminal says why. Always allow applies only where the agent still asks. `open_terminal`'s wait covers the keychain answer.
- **Attention, ask-once (5c9db8d).** Jnana sends no osascript notification. macOS gets the dock bounce, once per pending request or approval; system notifications remain on Linux (`notify-send`).
- **A busy holder that left (10c3dc0, 8d22996).** `connection_busy`, `list_connections` and the Activity line say when the holder left and when the hold frees ("frees HH:MM IST unless that agent resumes"). The error JSON has `frees_at`, and the hint says to Release or wait until then.
- **From the db side (89612ce, 605f87e).** An implicit-commit verb (DDL and the like) asks when a transaction is open, not only when Confirm commits is on: "{VERB} commits by itself: it would commit the open transaction (N writes) first." (or "writes not counted"). An agent's terminal open times each stage (sign-in 30 s, setup 20 s, schema read 20 s) and a failed or abandoned open closes its session.
- **File tabs on the query API (9c91815, 1630aed).**
  - **Confirmations without line parsing.** The query tab has `confirming()` and `confirm_answer`, and the terminal has `pending_confirm` and `confirm_answer`; the app reads those. A file run stops at its question: the statements before it run, the question waits, and the rest are `not_run`. The tab adds the message "Stopped after statement N" (or "Statement N wasn't run" after Esc or Cancel). An answer the user gave before isn't asked twice. An end-to-end test covers the stop (with `ConfirmToken::for_test`).
  - **What the server said.** Notices, warnings and Oracle DBMS_OUTPUT lines go to the tab's Messages and into the statement's receipt. Oracle query tabs run `DBMS_OUTPUT.ENABLE(NULL)` (logged as Internal activity) when they open and on reconnect (3b492ab; approved by the user for Phase 14). A user's `DBMS_OUTPUT.DISABLE` wins, even across a reconnect, and the open waits up to 20 s for the enable. After each statement except a top-level SELECT or WITH there is one more Internal line, `-- read DBMS_OUTPUT`.
  - **Export and explain.** `export` answers `{status, exported_rows, path, bytes, block}` with `status` `done`, `empty` (a warning), `failed` or `running`, and is refused with `transaction_open` while a file's transaction is open (the agent's terminal can't see its uncommitted rows). `explain` and `export` take `file` + `statement`.
  - **Editing a file.** `read_file` gives a `version`, `since_version`/`changed_since` and `user_typing`; `edit_file` takes `expect_version`, answers `version`, `written`, `added` and `name_lines_added`, with a per-name result in `names`.
  - **Small answers.** `list_tabs` shows a file's `transaction`; `describe` gives a NULL column default as JSON `null`; `check` notes on Oracle that LIMIT runs as FETCH FIRST (the block says `ran_as`).
- **Allow and Always allow, 14q (9 Dec; canvas "agent-allow" approved; 06f88dd, 14e9487).** This replaces the card's old Always allow, which raised the connection's access to Read and write: it no longer changes the access level. `access_changed` now means only that the user changed the agent's access on a connection it works on (3123e1d: Save on an edited connection keeps the agents' access, and the agent hears the change on its next answer).
  - **Kinds.** `AllowKind`: edits (UPDATE, INSERT, MERGE), deletes (DELETE, TRUNCATE), schema (CREATE, ALTER, DROP, RENAME) and the agent's own commits. Never covered: reads, PL/SQL and DO blocks, procedure calls, GRANT and REVOKE, users and roles, session and system settings, ROLLBACK and other transaction control. A card offers Always allow only when its whole input is one kind.
  - **Whose.** Per agent (client name) and per connection, stored in `AgentPrefs` with the time it was turned on. The user's own commits are a separate choice (`YourAllow`: commits, implicit commits, every-row writes, DROP), set on the Commit bar. Never on Production (the stored checks say no there).
  - **Jnana's own questions.** Each has its own switch in Preferences › Agents › Always allow, off by default and never offered on a card (`CoveredQuestion`): every-row UPDATE or MERGE (by edits), every-row DELETE or TRUNCATE (by deletes), DROP (by schema). A statement that commits by itself is covered by its kind, with no switch. ANALYZE that runs, and a transaction that holds the user's writes, always ask. When Jnana asks, the card shows that question (one ask) with Run anyway and never Always allow.
  - **Told and shown.** The block says "Always allowed"; Activity says "You chose Always allow Claude Code's edits on …" (and when it is taken back); the agent's answer says `by: "always_allow"` and `always_allowed`, and its next answer carries `always_allow_changed` after a change.
  - **The agent's COMMIT under Confirm commits.** Unless its commits are allowed, a COMMIT at the end of an input is not sent (`not_run`, `commit {status}`) and the transaction waits for the user's Commit bar; a COMMIT in the middle refuses the run. With commits allowed the tab commits after the run, tagged "Committed automatically · Always allow for …", and the answer says `commit.by: "always_allow"`.
  - **Automatic rollbacks.** A transaction rolled back while open (the auto-rollback time ran out, the session ended, the server rolled it back, or a statement in it failed) shows "Rolled back automatically · left open 5 minutes · 1 row change undone · 15:58" where the Commit bar was, appears in Activity, and the agent's next answer says `transaction_lost` (`ended_by: jnana`). Each write remembers who made it (the user or an agent).
- **Agent status and Release, 14r (9 Dec; canvas "agent-status" approved; 4728020).**
  - **Status follows the session.** Working (a step runs, shown at least 1 s), Active (60 s after a step), Waiting for you (a question, card or Commit of its is open), Idle (60 s quiet), Left (client gone, still holding: "Frees at 15:17 unless it comes back"), Released. One status for the Agent page header, the strips' chip and the status bar pill, with a step rail of the last 5 minutes (30 slots of 10 s). The status bar also shows the user's own commits.
  - **Release.** An icon button on the hold line, with a confirmation. The agent's terminals and files become the user's as they are; an open transaction stays open and is now the user's; a question or card of the agent that waits is cancelled; the agent is told (`released` at once if it was waiting, else on its next answer).
- **Retest fixes (cfa689d, 011da2d, 4728020).** `run_file` answers say `approved_on_card` or `not_asked`, and nothing that ran is in `not_run`; `user_prompt_open` covers any waiting question; file writes always ask on the card; a card's Run it no longer answers the tab's own question (interim, until the card shows Jnana's question); `edit_file` keeps names outside the edit and starts an insert on its own line; `explain` keeps file names; `wait_transaction` for a file comes last; `by: user` and `opened_by` stay the user's. A confirmed write keeps the pooled connection so its transaction isn't lost. Commit answers are truthful, a Run anyway commits automatically when its commit was held, `ended_by: jnana` is set, `not_run` is always present, a dry run reports `rows_would_change`, and `open_terminal` carries `agent_mode`.
- **Transactions on screen and in the guards (10 Dec; 6583074, 5038e5f, 5246bbf, 88657d9, 071d84e, a64ae4e, 02cce65).**
  - **Commit bar.** It shows for any open transaction: with writes, with nothing written yet (and who began it), or failed or aborted (Roll back to go on), with Confirm commits on or off and with the output collapsed. The status bar's "Transaction open" opens it. Writers and gutter marks are recorded on every connection.
  - **Guards.** An open transaction with writes counts in the badges and in the close, disconnect and reconnect guards, and now in the quit and window-close guard.
  - **Jnana's own BEGIN.** The guard BEGIN is rolled back at once when its statement fails before writing, and the run says so. A misspelled verb is guarded as a read. The gate asks no no-WHERE question for an UPDATE or DELETE no server can parse.
  - **Terminal blocks.** A write block shows how its transaction ended ("Saved · committed" or "Rolled back", by whom, automatically or not) with a matching rail. A question's block records how it was answered (button, Enter on the focused button, Esc, Cancel, another run, the agent's stop); typing another run leaves the question as Not run. Jnana's automatic COMMIT under Always allow records who sent it (`sent_by`), and every block of that transaction carries its outcome line (`txn_line`).
- **Agent answers made exact by the retests (10 Dec; 6a91c6c, 0c4a5e3, 3f5cf6a, d09275a, ed86a8f, 45a2b3f, 789908f).**
  - **Names.** "Take back" is now "Revoke" (Preferences and the strip). Release's icon is Unplug. The status reads Working while a terminal opens.
  - **Opening.** `open_terminal` never hangs on a taken-over terminal (it says what it waits for; `list_tabs` shows left terminals), waits the whole `wait_ms` for the macOS keychain and reports `waited_ms` and `connection_status`, opens its session at once, and every call carries `agent_mode`. `run_file` says it is waiting for the keychain before any card.
  - **Confirmations and cards.** `confirmation {statement, answer, by}` on every path (never reading a left prompt as Run anyway), `not_run` says why, and one card covers the writes up to the questioned statement (`card_covered`, kinds, `by: user_on_card`). `run_file` lists every statement not run with a step, `file_line` and `position`. `names_written` and `names_not_run`.
  - **Dry runs and writes.** `dry_run` on a run, `status: not_possible` with a why where none can be made, `rows_would_change_why`, `autocommit` stated, "read_write ran a schema change without asking" said. Statements with no known verb, and transaction control, get no write card. ROLLBACK reports what it undid. COMMIT with nothing open says so.
  - **Transactions never strand the agent.** One with 0 writes or aborted is never a wait on the user: `wait_transaction` answers at once with `holds_nothing` and a why, `rollback: true` rolls it back without a card, `export` is allowed. After Release the user's transaction says nothing for the agent to do. `wait_transaction` last is truthful (dry runs aren't transactions; times, `saved_since_last`). One step per `wait_transaction`.
  - **Other.** The agent's own COMMIT works under its commits allowance, also after its BEGIN (`commit_for_agent`). `list_connections` shows `always_allow`. Files and `list_tabs` say `saving` while autosave's write is pending, and a file back at its saved text is not unsaved. Handles stay stable across resume, and the agent's name wins over a stale dry-run name. Notices carry their time. The rollback reason names the limit. Release names a cancelled question and a running statement, and `opened_by` stays truthful after Release.
- **Live retests (9 to 10 Dec).** Done on Postgres (Always allow, a held COMMIT, the 5-minute auto rollback, Release), on Oracle, on MariaDB, and an exploratory Postgres run.
- **Open (10 Dec).**
  - A visible Jnana credit on the COMMIT block (Jnana sent it under the user's Always allow): needs a mockup first.
  - The card split: whether earlier writes should run before a questioned statement. Today one card covers the writes up to it. The user is undecided.
  - The quit-guard dialog's placement: no mockup yet.
  - QA runs after these.
