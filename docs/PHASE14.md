# Phase 14: agents that don't get stuck

Agents drive Jnana over MCP (docs/AGENTS.md, phases 8 to 12). Fresh agents tested every tool on 7 Dec 2026, against Local Postgres and podimpl reads, and kept losing turns in the same places:
- asking the user whether they committed;
- waiting on a dialog with no word back;
- refusals over query names;
- errors they couldn't act on;
- several calls just to learn the schema.

This phase removes those dead ends. Agents should be able to do the same work in fewer calls, with no guessing, and never stall without saying why.

Status: **proposed**. The decisions below are open until the project owner approves them. UI changes (14a's Commit bar line, 14b's waiting line) are drawn as a canvas first ("Jnana phase 14: agent control", with an entry-points board), per the standing rule. They are built only after approval. Everything else is server-side, in the MCP tools and the bridge.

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

## Decisions (open, for the project owner)

1. **Names are filled in, not required (14c).** A statement sent without a name gets Jnana's generated one (`named_by: jnana`). A name the agent gives still wins. *Alternative:* keep `name` required.
2. **`wait_transaction` waits 10 minutes by default (14a),** like approvals. It returns `still_open` after that, and the same call resumes.
3. **Long waits stay blocking by default (14b).** `async: true` on `ask_user`, `ask_to_run`, `run` (approval) and `wait_transaction` returns a `request` id at once, and `wait` collects it. *Alternative:* make async the default.
4. **Short terminal handles (14g):** `t1`, `t2`… per client, accepted alongside today's numeric ids and titles. The numeric `id` stays in answers for one release.
5. **MCP resources (14f) are in scope:** the catalog, read only, under `jnana://<connection>/…`.
6. **No new access levels.** Everything here works within the access the user already gives (none, read, ask before writes, read and write).

## Parts and owners

Build order: 14d first (the error shape the others use), then 14a, 14b and 14c, then 14e and 14h, then 14f and 14g.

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
- **Restarts.** When the bridge's socket breaks and reconnects, the first answer after it carries `"jnana_restarted": true` and "your terminals and requests are gone; open_terminal again". The bridge retries the call once after reconnecting, only for reads (`list_connections`, `list_tabs`, catalog tools). It never retries a statement.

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
| `no_access` | Connection hidden or no access |
| `read_only` | Write with read access (existing) |
| `needs_user` | 14b |
| `transaction_open` | A tool that can't run inside an open transaction (existing) |
| `no_terminal` | No terminal open, or the handle is unknown |
| `not_yours` | Someone else's terminal or file where yours is needed |
| `bad_args` | Missing or invalid argument; `hint` names it |
| `names_extra` | More names than statements |
| `declined` | The user said Don't run |
| `timeout` | A run passed its wait |
| `disconnected` | The connection or session is gone |
| `jnana_gone` | The window or app is gone |
| `internal` | A bug; `message` says what |

- A test walks every tool's refusal paths, through its unit helpers, and checks that each has a code.
- The bridge's own errors (`NOT_RUNNING`, a broken link) use the same shape.

## 14e: dry run inside a transaction (E6)

- With a transaction open, `dry_run` wraps the statement in `SAVEPOINT jnana_dry … ROLLBACK TO SAVEPOINT jnana_dry` instead of `BEGIN … ROLLBACK`. The lines are drawn faint ("added by Jnana"), as now.
- **DDL inside an open transaction:**
  - **Oracle and MySQL/MariaDB:** refused, because these commit implicitly (`code: transaction_open`, hint: "DDL would commit your open transaction").
  - **PostgreSQL:** runs under the savepoint, because its DDL is transactional.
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

- Nothing runs. It uses `jnana_db::safety::classify`, the agent's access (`AgentPrefs::access_to`), Confirm commits and Production rules, and 14c's naming.
- `batch` runs `check` over its steps first and refuses up front (with the per-step reasons) instead of stopping partway, unless `stop_on_error` is false.

## Entry points

There's no new shortcut or menu. Agents reach everything through MCP tools. The user sees:
- **14a:** the Commit bar line and the status bar text (canvas board CommitWait).
- **14b:** the existing dialogs (unchanged), and Activity steps for `needs_user` answers ("Waiting for you to turn on agent mode").
- **Unchanged:** Preferences › Agents, Edit connection › Agents, the agent strip in the terminal.
- **Docs:** `docs/AGENTS.md` (tools table, error codes) and the bridge's `instructions` text (`bridge.rs`).

The entry-points board on the canvas lists these and confirms no shortcut clashes.

## Tests

Unit and headless tests are written with the code. They run together in the QA phase.
- **app:** error codes per refusal path; `needs_user` mapping; request lifecycle (`wait`, disconnect); name filling and mismatch; handle resolution; `check` per access and environment.
- **terminal:** savepoint wrap text per engine; the Commit bar waiting state.
- **db, live:** savepoint dry run on Postgres, MariaDB and Oracle (`dev/` seeds); DDL refusal on Oracle and MySQL.
- **Acceptance:** a fresh agent (`claude -p` with only the jnana tools, as on 7 Dec) runs a script on Local Postgres covering E1 to E10. It passes when there's no `ask_user` for commits, no silent wait, no name refusal, every error has a code, and orientation takes one call.

## Docs

`docs/AGENTS.md`: tools, codes, async requests and handles. `docs/HLD.html`: the agents section (requests, error contract, savepoint dry run). Both are updated in the same branch as the code.

## Status

Not started. Waiting for the decisions above and the 14a/14b canvas.
