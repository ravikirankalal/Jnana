# Phase 17: code mode

Today an agent works Jnana through 39 MCP tools, one round trip each, and every answer passes through its context even when it needs one number from it. Code mode gives the agent one tool, `codemode`. The agent writes a short JavaScript function against a `jnana.*` API that has the same tools. Jnana runs it in a sandbox inside the app and sends back only what the function returns.

The pattern is Cloudflare's Code Mode (https://developers.cloudflare.com/agents/tools/codemode/). Jnana keeps its contract, so an agent that knows it feels at home: one `codemode` tool taking `{ code }`, `codemode.search` and `codemode.describe` to find the API, and the answer `completed`, `paused` or `error`. The runtime is Jnana's own, because Cloudflare's runs only on Workers.

Status: **implemented, QA pending** (built on branch `phase17/codemode`; the user's decisions of 12 Dec are decisions 46 to 48, and what was built differently is under "Built differently from the design"). Design history: 10 Dec 2026; renumbered from 16 on 11 Dec, after Phase 16 became agent activity and the design system). The decisions below are the project owner's. Canvas "Jnana phase 17: code mode" (https://claude.ai/artifact/53VCGdh5s7CyFd4tvFiXGA, source in `docs/prototype/phase17-codemode/project/`), redrawn on 11 Dec on the design system (`docs/PHASE16.md`, `crates/ui/src/system`) and on Agent activity's layout, with the system's additions below waiting for review; reviewed the same day for coverage (its "Every scenario" page maps every scenario of a run to a board, and draws the ones that were missing) and consistency; the owner's answers of 11 Dec (decisions 11 to 30) and agent names (decisions 31 to 38) applied the same day; then one agent per connection always on (decision 29 corrected), answers as plain facts (AnswerFacts), agents' questions leaving Jnana (17-0, decisions 39 to 43) and agent work in query, table and file tabs (three tools there, approved on 11 Dec, decision 44). **Canvas approved by the project owner on 11 Dec** with the three tools; implementation started the same day on branch `phase17/codemode`, built from reusable modules (see Modules).

## The rule this phase must keep

CLAUDE.md's transparent agency. The JavaScript is the agent's own working and stays inside Jnana. What the code *does* is shown like any other agent action:

- Every statement the code sends is a normal agent block in the agent's terminal, with its SQL and its reason, on the strip, the Agent page and Activity.
- The gates don't change: agent mode, the access level (Production: no access), dry runs, Run it or Don't run, the typed name, Always allow, the Commit bar.
- While a code run is alive the user sees it, even between steps and even when the agent itself is not calling (decision 6).
- Stop ends the whole run. The agent is told which steps ran and which did **not run**. It never gets `completed` for a run the user stopped, or one that is still waiting for the user.

## Decisions (the project owner's answers, 10 Dec)

| # | Decision |
|---|---|
| 1 | Jnana builds code mode in, with Cloudflare's contract. MCP stays the way in: `codemode` is a tool of `jnana --mcp`. Clients that wrap Jnana with Cloudflare's own library keep working through the plain tools. |
| 2 | JavaScript, run by QuickJS embedded in the app (`rquickjs`). `codemode.describe` gives TypeScript declarations; the code runs as plain JavaScript. |
| 3 | A paused run stays alive in the app (no replay). The agent picks it up again with `wait`. |
| 4 | Saved code (Cloudflare's "snippets") exists. Agents save and run it. It is never shown in the UI: no list, no sidebar, no ⌘K, nothing next to the `.sql` scripts. |
| 5 | Preferences › Agents gets one quiet line to remove what agents saved: "Agents saved 4 pieces of code for reuse · Clear". |
| 6 | The JavaScript is never shown to the user. A code run is shown as a state: the agent's status, the strip, the Agent page and the step rail show it clearly while it lives. |
| 7 | Code mode is on whenever agents are on. No separate switch. |
| 8 | Code mode only: the agent is offered `codemode` and a few direct tools, not all 39 (see Tools offered). No way back to all the tools. |
| 9 | Every Activity row a code run made keeps a reference to the code that ran it, for debugging. It is not shown to the user (see Debug reference). |
| 10 | The limits are settings, in Preferences › Agents. |

The owner's answers of 11 Dec, on the canvas's open items and proposed notes:

| # | Decision |
|---|---|
| 11 | **The agent leaves while its code runs** (not waiting for the user): the run stops at once, "Stopped: Claude Code left" (with agent names, decision 31, it reads "Stopped: RaviBot left"). The running statement is cancelled; the rest does not run. It does not wait for the hold to free. |
| 12 | **The memory limit** ends the run like the other three: Stopped at a limit (`stopped`, `by: "limit"`), not an error. |
| 13 | **Jnana quits** while a run is alive: `stopped`, `by: "jnana"`. After restart the results' Activity marks the run "Stopped: Jnana quit", the rest not run. The agent learns it on `resume` or its next call. |
| 14 | **Steps on another connection**: one pointer line in the run's thread; the steps show in full in that connection's terminal. |
| 15 | **Compact or full**: Phase 16's rule. Finished quick reads are compact; slow steps, writes, anything that waited for you, and failed or refused steps are full. |
| 16 | A step carries both numbers: "Step 263 · code run c4, step 6". |
| 17 | Time spent waiting for the user does not count toward Whole run; the elapsed time shown stays wall time. |
| 18 | After Stop, the agent stays Active for 60 s with "You stopped code run c4". |
| 19 | A statement cancelled by Stop reads "Cancelled. · code run stopped". |
| 20 | A limit setting shows "applies to the next run" only while a run is alive. |
| 21 | Counts count steps everywhere. A write that never ran stays in the list as a Not run row. |
| 22 | Stop code run is only in the Agent page's header and the strip. The run's head in the log only selects and opens its exact answer. |
| 23 | The Agent page's tab counts count the entries shown. |
| 24 | A run of up to 10 steps shows them all; a longer one folds to its last five, with "Show N more". |
| 25 | A paused run with nothing pending (the agent is not calling, nothing waits for the user) is drawn as Running code, paused. |
| 26 | `busy` (a second `codemode` call while the agent's run is alive) is an entry under All only. |
| 27 | An out-of-range limit: a red message under the field; the value is not saved until it is in range. |
| 28 | The other notes drawn are accepted as drawn: `by: "jnana"` (decision 13) and the pointer line (decision 14). |
| 29 | **One agent per connection** (corrected 11 Dec). Several agents may be connected to Jnana at once, each on its own connections. A connection one agent holds refuses the others with `connection_busy`, as today (14i), naming who holds it and since when. There is no limit of one agent at a time. The Preferences switch "One agent per connection", which turned the rule off, is removed: the rule is always on. |
| 30 | At most one code run per agent session: a second `codemode` call while its run is alive answers `busy` (decision 26). Several agents may each have one run alive at once, on different connections; each run has its own Stop on its connection's header and strip, and the status bar shows each. One run may touch two connections (decision 14), and a step on a connection another agent holds is refused with `connection_busy` like any refused step. Both are drawn (K2, K4, K5, K6). |

The owner's decision on agent names (11 Dec): "agents should register themselves with a name apart from just Claude, because different sessions may connect and we will not know the difference"; "a proper noun with bot suffix … details about agent connected should be available only when details are asked … like RaviBot". The agent names itself; Jnana adds the folder. See Agent names.

| # | Decision |
|---|---|
| 31 | **Every agent session registers a name** before any other tool: a proper noun ending in "Bot", one word, letters and digits, at most 20 characters ("RaviBot", "OrdersBot"). |
| 32 | **The name alone is shown**, everywhere an agent shows: the status bar pill ("RaviBot · running code on shop-dev · 6 steps"), the strip, the terminal block's agent label, Agent activity's thread heads and header, the results' Activity rows, Allow and Run it cards, the first-connection dialog, history. |
| 33 | **Kept with each row.** Every Activity and history row stores the name its session had when the row was made, so old rows still say which session did it. One exception: after a rename, the session's terminal blocks and notes switch to the new name (QA pass 2), so a terminal shows one name per session. |
| 34 | **Details only when asked.** Clicking the name or its AgentMark opens the agent's details (AgentDetails): the program Jnana checked and its path, the folder it runs in (read by Jnana from the agent's process), its purpose if given, when the session started, its session id, and what it holds. None of it shows anywhere else. |
| 35 | **You can rename it** from its details (Rename…). The new name follows the same rule and shows from then on; the agent is told in its next answer. Rows made before keep the name they were made under. |
| 36 | **Answers.** A tool before `register` answers `needs_name`; a name that breaks the rule `bad_args`; a name another live or held session has `name_taken`, with a free one suggested ("OrdersBot2"). `resume` keeps the session's name. |
| 37 | **Entry points.** The name opens AgentDetails wherever it shows; Rename… is in AgentDetails only. No shortcut or palette command. |
| 38 | The first-connection dialog shows the name when the agent's first call was `register` (the bridge sends it with its hello), with the program and folder, because the user is deciding whether to let it in. Otherwise it says "An agent" with the program, and the name comes on the agent's first step. |

## 17-0: agents' questions leave Jnana

The owner (11 Dec): "Just get rid of agent prompts. Like an agent giving options in the terminal for user to make a decision, which is not part of the app. Other prompts like commit, rollback, run, allow, etc stay the same, both for agent and user." Agents ask their questions in their own client (Claude Code's chat, say), not in Jnana.

| # | Decision |
|---|---|
| 39 | **`ask_user` is removed**: from the tools offered, and from the `jnana.*` API in code mode. |
| 40 | **What goes with it:** the terminal's question block and its options, its pointer in Agent activity ("Answer in Terminal 2"), the "Waiting for your answer" status (and "Waiting for your answer · code run"), its notification and Bring Jnana to the front for it, and the "You answered …" stamp. In `docs/AGENTS.md`: the `ask_user` tool and its sections, and `waits_for: "question"`. |
| 41 | **Every confirm stays, for agents and the user, exactly as today:** Allow / Always allow / Don't run, Run it with the typed name on Production, Run anyway, Commit / Roll back, and the table's Review. |
| 42 | **`ask_to_run` stays** (owner, 11 Dec): it hands the user a statement to run in the terminal's prompt; it offers no options. |
| 43 | **`annotate` stays** (owner, 11 Dec). |
| 44 | **The three new tools are added** (owner, 11 Dec): `open_file` with no path, `open_table` and `delete_file`, as "New tools" describes. |
| 45 | **Built from reusable modules** (owner, 11 Dec): the sandbox as its own crate, the design system additions as components, the store, identity and run state as separate modules (see Modules). |

The owner's decisions of 12 Dec, while the built phase was reviewed:

| # | Decision |
|---|---|
| 46 | **The results' Activity shows a run's detail inline under its row.** There is no side pane in Phase 17. A side pane or table layout is a later Activity redesign. |
| 47 | **On a terminal block from an agent's step,** the agent's name keeps linking to the step (Agent activity with that step selected), and the agent's mark opens AgentDetails. |
| 48 | **An agent's pending table cells use the Agent tint with a 2 px bar;** the user's own pending cells stay Warning. |

Owners: shell-owner removes the tool (`agents/collab_tools.rs`, the tool list, the code-mode API and `.d.ts`), the waiting status, the notification and Agent activity's question entries and pointer; terminal-owner removes the terminal's question block and its keys. Old Activity and history rows of `ask_user` stay readable as they were.

## What the agent sees

### Tools offered

`tools/list` holds:

| Tool | Why it stays direct |
|---|---|
| `codemode` | The way to do everything else |
| `register` | Names the agent's session before any other tool (decision 31, see Agent names) |
| `list_connections` | The first call of nearly every session; cheaper direct |
| `describe` | One object's columns; cheaper direct |
| `wait` | Picks up a paused code run (and the async requests it had before) |
| `stop` | Ends a code run, or what the terminal runs |
| `resume` | Takes an earlier agent session back after a restart |

Every other tool is a function of `jnana` inside code. There is no way back to the full list (decision 8).

### `codemode`

```
codemode({ code: string, reason: string, terminal?: "t1", wait_s?: 120 })
```

- `code` is an async arrow function: `async () => { … return value; }`.
- `reason` is required, as on `run`. It is shown on the strip, the Agent page and Activity, and every step of the run carries it (a step's own `reason` is shown after it).
- `terminal` is the run's home terminal, where its state shows. Left out, the agent's terminal in front is used; with none open, the first call that needs one opens it as `open_terminal` would.
- `wait_s` is how long the call waits before answering `paused` (default 120 s). The run goes on after that.

The tool's description says, in a few lines: write an async arrow function; the globals are `jnana` and `codemode`; find functions with `codemode.search`, read their types with `codemode.describe`; every SQL statement is shown to the user and goes through their approvals; no network, files or timers.

### Inside the sandbox

```ts
declare const jnana: {
  run(a: { terminal: string; sql: string; reason: string; wait_s?: number }): Promise<RunAnswer>;
  search_objects(a: {...}): Promise<...>;
  // one function per tool, same name, same arguments, same answer as the MCP tool
};
declare const codemode: {
  search(query: string): Promise<{ results: { path: string; summary: string }[] }>;
  describe(path: string): Promise<string>;        // TypeScript declarations
  save(name: string, a: { description: string }): Promise<void>; // saves this run's code
  run(name: string, input?: unknown): Promise<unknown>;          // runs saved code
  list(): Promise<{ name: string; description: string; saved_by: string }[]>;
};
console.log(...)                                   // comes back as logs
```

- Functions keep the MCP tool names (`jnana.search_columns`), arguments and answers, so `docs/AGENTS.md` stays the one reference. The `.d.ts` is generated from the tools' JSON schemas.
- Not available in code: `codemode` itself (no nesting), `wait` and `requests` (code simply awaits), `resume`.
- A tool's error answer becomes a thrown `JnanaError` with the usual `code`, `message` and `hint`. A refused or declined write throws too, so code can catch it or let it end the run.
- `ask_to_run` works in code and pauses it until the user runs the statement or clears it. `ask_user` is not in the API (17-0).

### Answers

```
{ status: "completed", run: "c3", result, logs?, steps }
{ status: "paused",    run: "c3", pending: [{ step, tool, waits_for: "approval"|"ask_to_run"|"commit", request }], steps }
{ status: "error",     run: "c3", error, logs?, steps, not_run }
{ status: "stopped",   run: "c3", by: "user"|"agent"|"limit"|"jnana", logs?, steps, not_run }
```

- `steps` counts what happened: `{ done, refused, declined, failed }`, and lists each step that did not end `done` with its tool, block and error. It is never silent about a step.
- `not_run` says plainly what did not happen: the step that was waiting when the run ended ("Run it card for UPDATE orders… was cancelled, nothing ran") and that the code after it did not run.
- `result` is cut over 100 KB with a note saying so, as long output is today.
- A transaction the run left open is in `transaction`, as on `run` (`next: "wait_transaction"`). Ending the run never commits or rolls back by itself.

### Paused runs (decision 3)

- When a step needs the user, the code waits inside the app. It waits only at the existing confirms: Allow / Don't run, Run it with the typed name, Run anyway, a Commit, the table's Review, or a statement handed over with `ask_to_run` (never at a question: 17-0). If the call's `wait_s` passes first, the agent gets `paused`; the run stays alive.
- `wait({ run: "c3" })` waits again and answers like `codemode`.
- A run lasts as long as the agent is there. If the agent leaves, the run stops at once (`by: "agent"`, "Stopped: Claude Code left"; decision 11): the running statement is cancelled and the step that waited is cancelled (its card closes, "Cancelled: the agent's code run ended"). It does not wait for the hold to free. If the connection is released, the run ends the same way. If Jnana quits, the run ends `stopped`, `by: "jnana"`, and after restart the results' Activity marks it "Stopped: Jnana quit" (decision 13). The agent learns it on `resume` or its next call.
- One run per agent session (decision 30). Several agents may each run code at once, each on its own connections (decision 29). A second `codemode` from the same session while its run is alive answers `busy` with the hint "wait for run c3, or stop it"; it is an entry under All only (decision 26).
- Waiting for the user does not count toward Whole run; the elapsed time shown is wall time (decision 17).

### Limits

The first four are settings in Preferences › Agents › Code runs (decision 10); the values are the defaults. A run takes the values in force when it starts. The limit hit is named in the answer's `message` with its value.

| Limit | Default | When reached |
|---|---|---|
| Code time | 30 s of JavaScript running, not counting waits for the database or the user | `stopped`, `by: "limit"` |
| Whole run | 30 min while the agent is present, not counting waits for the user (decision 17) | `stopped`, `by: "limit"` |
| Memory | 64 MB, a ceiling on the run's JavaScript heap, not a reservation (a typical run uses a few MB); setting range 16 to 256 MB | `stopped`, `by: "limit"` (decision 12) |
| Steps | 200 calls of `jnana.*` | `stopped`, `by: "limit"`; the hint suggests splitting the work |
| Network, files, processes, timers | none, not a setting: QuickJS has no such API and Jnana adds none | — |

Disk is not a setting: code can't write files. What Jnana itself stores for code mode is small and bounded by fixed caps:

- Saved code: at most 64 KB each and 200 pieces. Over that, `codemode.save` throws with a hint to replace or drop older code (the agent can save under an existing name).
- Run records: one file per distinct code (by hash, so a run repeated 100 times is stored once), at most 64 KB each, pruned with Activity's retention.

## What the user sees (decision 6)

A code run is never shown as code. It is shown as what it is to the user: the agent working in one go, with every statement visible.

- **Status.** The agent status (14r) gains **Running code**. It holds for the whole run, between steps too, even while the agent itself is not calling (paused). Waiting for you still takes priority while a card or handed statement of the run is open, and names what it waits for: "Waiting for your OK · code run", "Waiting for you · code run" for a statement handed over with `ask_to_run` (and, once a run has ended with its transaction open, "Waiting for your Commit" as today). The chip shows the steps so far: "Running code · 7 steps".
- **Strip.** The agent's strip reads "Running code: <reason>" with the step count and how long it has run. Its Stop says **Stop code run**.
- **Step rail (the live graph).** A code run draws as one band across the slots it covers, from start to end. Its steps are ticks on the band. Slots where it waited for the user take the waiting colour. A paused run's band keeps growing while it lives, so a quiet run never looks idle.
- **Agent page.** The header shows the run's state and reason. Its steps are grouped under the reason, in order, each a normal step row linking to its block. Stop code run is the header's action and the strip's, nowhere else; the run's head in the log only selects and opens what the agent was told, as plain facts (decision 22). Finished quick reads are compact; slow steps, writes, waits for you, failed and refused steps are full (decision 15). Up to 10 steps show; a longer run folds to its last five with "Show N more" (decision 24). Steps on another connection are one pointer line in the run's thread (decision 14). The tab counts count the entries shown (decision 23).
- **Terminal.** Steps are ordinary agent blocks. Each one's agent line ends "· code run c3, step 4"; on the Agent page a step carries both numbers, "Step 263 · code run c4, step 6" (decision 16).
- **Activity.** Rows of one run are grouped under the reason, with a count of steps and the outcome (Completed, Stopped by you, Stopped at a limit, Stopped: Claude Code left, Stopped: Jnana quit, Ended: you released the connection, Error). A write that never ran stays as a Not run row (decision 21).
- **Answers as plain facts** (the owner, 11 Dec: "Why are we still showing raw json in the activity panel?"). Wherever an answer is shown (Agent activity's entries and run heads, the results' Activity detail pane, the case boards), it is "What RaviBot was told" as plain facts (`AnswerFacts`), e.g. Status: Stopped · Run: c4 · By: You · Steps: 7 done, 0 refused, 0 declined, 0 failed · Not run: The code after step 7 did not run. No braces, quotes or snake_case keys; SQL and database messages stay mono. The verbatim JSON is never drawn: Copy exact answer copies it, and the Activity export keeps it, so the user can still check exactly what the agent was told. Phase 16's built Agent activity shows the JSON today; shell-owner moves it to AnswerFacts in this phase (17k).
- **Stop.** One confirmation-free click, as today. The statement that is running is cancelled ("Cancelled. · code run stopped", decision 19), a waiting card closes, and the group says "Stopped by you · 7 done, the rest not run". The agent stays Active for 60 s with "You stopped code run c4" (decision 18).
- **Preferences › Agents.**
  - "Agents saved 4 pieces of code for reuse · Clear" (decision 5). Shown only when there is any. Clear asks once, then deletes all of it.
  - **Code runs**: the four limits (decision 10), each a number field with its unit and a Reset to default. Out of range: a red message under the field, not saved until in range (decision 27). "Applies to the next run" shows only while a run is alive (decision 20).

Nothing else is added: no code view, no Scripts entry, no ⌘K command, no shortcut.

## Debug reference (decision 9)

Every Activity row (and the history row behind it) that a code run made carries, unseen:

- `code_run`: the run's id, unique across sessions (`c3` in answers is the short form);
- `code_step`: the step's number in the run;
- `code_sha`: the SHA-256 of the code that made the call. For a call made inside saved code run by `codemode.run`, the saved code's own hash, plus `code_saved` with its name.

The code itself is kept by hash in `<config dir>/agent-code/runs/<sha>.js`, with a small index of runs (`runs.jsonl`: run id, session, client, reason, start, end, outcome, sha). It is pruned with Activity's own retention, never sooner than the rows that point to it. Clear in Preferences removes saved code only, never these run records, so old Activity rows keep resolving.

None of it is shown in the app. It is in the Activity export, in the agent's answers (`run`), and in the files above, for whoever debugs.

## Saved code (decision 4)

- Stored in `<config dir>/agent-code/` as one JSON file per name: `{ name, description, code, saved_by, saved_at, uses }`. Never under a script folder.
- `codemode.save` saves the code of the run that calls it. A save is a step like any other: the agent's terminal shows "Saved code 'Table sizes' for reuse".
- `codemode.run(name, input)` runs saved code inside the current run. Its steps show like the run's own. Saved code passes the same gates; it has no standing of its own.
- Any agent can use any saved code. `saved_by` is the client's name.

## Agent names (decisions 31 to 38)

Several sessions of one program (two Claude Code windows, say) look the same today: Jnana names a client by its program. So every agent session names itself, and Jnana shows that name and nothing else, with the details one click away.

### The contract (shell-owner)

```
register({ name: string, purpose?: string })
→ { status: "registered", name: "RaviBot", session: "as_7f3a91c2" }
```

- **The rule.** One word, a proper noun ending in "Bot": `^[A-Z][A-Za-z0-9]{0,16}Bot$`, at most 20 characters. Compared without case for uniqueness ("ravibot" is RaviBot).
- **First.** `register` is in the tools offered (code mode's direct list, next to `list_connections`). It is not a `jnana.*` function: a code run belongs to a session that already has a name. Any other tool before it answers, in the usual error shape:
  `{"code": "needs_name", "message": "Register a name before any other tool", "hint": "call register({name}) first: one word ending in Bot, letters and digits, up to 20, e.g. RaviBot"}`.
- **Through the hello.** When the agent's first call is `register`, the bridge (`agents/bridge.rs`, `hello_line`) adds the name to its hello: `{"hello": {"client": "Claude Code", "name": "RaviBot"}}`. `serve` (`agents/mod.rs`, the hello) passes it with `Job::Hello`, so the first-connection dialog can name the agent (decision 38). A hello without a name is accepted as today; the session then waits for `register`.
- **Errors.** A name that breaks the rule: `bad_args`, "A name is one word ending in Bot: letters and digits, up to 20 characters", hint "e.g. RaviBot". A name another live session has, or one that left and can still resume (its 15-minute grace, 14j): `name_taken`, with the hint naming a free one ("use another name, e.g. OrdersBot2"). New codes for the AGENTS.md table: `needs_name`, `name_taken`.
- **Once.** `register` again with the same name answers `registered` again; with another name, `bad_args` "This session is RaviBot; only the user can rename it". The agent can't rename itself, so a name the user has seen keeps meaning one session.
- **Resume** (14j) keeps the session's name; its answer has `name`. A session renamed by the user resumes under the new name.
- **Renamed by the user.** The agent's next answer carries `"renamed": {"from": "RaviBot", "to": "ShopBot", "by": "user", "at": "15:20:04"}`, once.
- **Folder.** Jnana reads the agent process's working folder from the peer, as `peer::program` reads its path (Linux `/proc/<pid>/cwd`; macOS `proc_pidinfo` with `PROC_PIDVNODEPATHINFO`), for the bridge's parent as for its path. If it can't be read, the details say "not known". The agent never supplies it.
- **Stored.** The session keeps `name`, `purpose`, `folder`. Activity and history rows store `agent_name` with the row (db-owner, schema bump with `code_run`), so old rows keep the name they were made under. Allowed clients in Preferences stay matched by program name and path, as today; the name is per session, not an allowance.

### What the user sees

- The name alone, everywhere (decision 32), with its AgentMark (initials of a one-word name: "Ra").
- Before a session has registered, the few lines about it say "An agent" (the `needs_name` answer, the dialog without a name).
- **AgentDetails** (new, design system): a kit Popover from the name or AgentMark, click or hover after a delay; Esc or a click outside closes it. Name; Program and Path (as Jnana checked them); Folder (read by Jnana); Purpose; Started; Session id; Holds; a line saying which facts Jnana read and which the agent gave; **Rename…** (a field with the rule under it; Rename saves only a name that follows the rule, the field takes Danger with the message otherwise).

## Agent work in query, table and file tabs

The owner asked (11 Dec) to see how each agent action in a query, file or table tab shows. Canvas page "Query, table and file tabs" (cases F1 to F9, T1 to T7), one story: RaviBot on shop-dev, session steps 397 to 414, code runs c20 and c21. Each action shows in three places, the same whether the agent calls the tool directly or a code run makes it a step:

- **In the tab where it happens**: the strip names the agent and what it is doing in the agent's own words (today's strings: "is working in this file with you. Its edits are undone with ⌘Z.", "is editing this file with you. ⌘Z undoes its edit.", "is working in this table. You can filter, sort and edit too."). During a code run's step the strip reads "Code run c20, step 3: …" with Stop code run. Lines the agent added or changed, filter pills it set, rows it marked and cells it edited carry `Tone::Agent.tint` with a 2 px Agent bar until a save (lines) or Review (cells).
- **In Agent activity**: an EventRow, compact when quick and done (open, read, save, release, filter, read rows, export), full when it changed something or waits for you (edit with its LineDiff, create, mark, edit cells, run the file, delete, Review), with a pointer to the tab's own prompt; answers as plain facts (AnswerFacts).
- **In the results' Activity**: one row per step, as today, with the agent's name.

| Action | Tool | Shown |
|---|---|---|
| Open a new untitled query tab | `open_file` with no path (**proposed**) | F9 |
| Open a file the user keeps | `open_file` (path) | F1 |
| Edit lines | `edit_file` | F3: the lines tinted in the tab; LineDiff in the log; ⌘Z undoes |
| Save | `save_file` | F4 |
| Create a file | `open_file` (new path and text) | F2 |
| Run one statement, as a code run's step | `run_file` (statement) | F5 |
| Run the file | `run_file` | F6: its write waits for Run it on the approval card in the agent's terminal; files can't be dry-run yet |
| Delete a file | `delete_file` (**proposed**) | F7: asks the user in the file's tab |
| Release the file | `release_file` | F8 |
| Open a table tab | `open_table` (**proposed**) | T1 |
| Filter, read rows, mark rows, as a code run's steps | `table_query`, `table_read`, `table_mark` | T2 |
| Edit cells (pending), ask for Review | `table_edit`, `table_review` | T5 |
| The user's Review and Apply | (the user) | T6: the user's stamp; `applied`, `rows_written` |
| Export | `export` | T7 |

### New tools (decision 44, approved 11 Dec)

All three are built in 17l. Each takes `reason` (one sentence the user reads in Activity), as every tool does, and goes through the same gates and Activity rows.

- **`open_file` with no path**: `{reason, connection?}` opens a new untitled query tab on the agent's connection (as ⌘T does), held by the agent. Answer: today's `open_file` answer with `path: null`, `title` ("Query 3"), `lines: 0`. No gate: nothing is read or written. The user sees the tab with the strip; `save_file` later needs a path. Today `open_file` needs `path` or a tab the user opened.
- **`open_table`**: `{table, connection?, reason}` opens that table's tab (as the sidebar does), held by the agent, then `table_query`/`table_read`/`table_mark`/`table_edit` work in it as in a user's table tab. Answer: `{step, handle, table, rows, columns}`. Gate: the agent's access on the connection (No access refuses). Today an agent can only work in a table tab the user opened (`open_file` with `file`).
- **`delete_file`**: `{file | path, reason}` asks to delete a file the user keeps. **It asks the user, like a write**: a card in the file's tab (opened to ask when it isn't open), "RaviBot wants to delete reports/old_totals.sql", with Don't delete (focused; Esc) and Delete; Always allow never covers it. Delete moves the file to the system Trash, so the user can take it back. Answer: `{step, status: "deleted" | "declined" | "no_answer", path}`; while the card waits, the call (or the code run's step) waits as for a write, and Needs you counts it. Agent activity shows "wants to delete old_totals.sql" with the pointer "Delete or Don't delete in old_totals.sql", then the user's stamp. A file with unsaved changes, or one the user has open and is typing in, is refused (`unsaved_changes`), nothing asked.

## How it works

```
agent ──MCP── jnana --mcp ──agent.sock── Jnana
                                          └─ code run (QuickJS, its own thread)
                                               └─ jnana.* ──> the same tool dispatcher as MCP calls
```

- The sandbox runs on its own thread with QuickJS's memory limit and interrupt handler. The interrupt is how Stop and the code-time limit end JavaScript that loops.
- `jnana.*` functions are host functions returning promises. Each call goes to the existing dispatcher with the agent's session, the reason, and the run and step ids, so every gate, block and Activity row is exactly the one a direct call makes.
- A run is an entry in the agent session (`code_runs`), with its id, home terminal, reason, state (running, waiting, ended), steps and timestamps. The status, the strip, the rail and Activity read it.

## Modules

The owner asked for modular components that are reused to build this (11 Dec). Each piece below has one job, a small public API and its own tests, and knows nothing of the screens that use it.

| Module | Where | Owner | Job | Reused by |
|---|---|---|---|---|
| `jnana-codemode` | new crate `crates/codemode` (no UI, no app or db dependency) | shell-owner | The sandbox: `Engine` (QuickJS via `rquickjs`), `Limits` (code time, whole run, memory, steps), `Interrupt` (Stop, limits), a `Host` trait the embedder implements (`call(tool, args) -> Future<Result<Value, HostError>>`, `log(line)`), `RunOutcome` (completed, paused, error, stopped with `by`), `Api` built from the tools' JSON schemas (`.d.ts`, `search`, `describe`), and `code_sha`. Pure, unit-tested headlessly | The `codemode` tool (17b); any later scripted feature |
| Design system additions | `crates/ui/src/system/` | shell-owner (ds) | RunMark, RunHead, AnswerFacts, LineDiff, NumberSetting, AgentDetails, and StepRail/EventRow/StatusHeader/Disclosure's new props (Design system additions) | Agent activity, the strip, the status bar, the terminal, file and table tabs, the results' Activity, Preferences |
| `AnswerText` | `crates/ui/src/system/answer_facts.rs` (pure part) | shell-owner (ds) | Turns an answer `Value` into ordered plain-word facts (labels, codes in words, `by` as who, steps, transaction); no drawing | AnswerFacts, the Activity export's readable column, tests |
| `CodeRuns` store | `crates/db` (`agents::code_runs`) | db-owner | Run records by `code_sha`, `runs.jsonl`, saved code (caps), pruning with Activity's retention, the limits in `AgentPrefs`, `agent_name` and the `code_*` fields on rows | 17b, 17c, 17e, 17h |
| Agent identity | `crates/app/src/agents/identity.rs` | shell-owner | The name rule, `register`, `name_taken` suggestions, the peer's folder, renames | Every place a name shows, AgentDetails |
| Run state | `crates/app/src/agents/code/run.rs` | shell-owner | A run's live state (`code_runs` on the session) as one observable entity: id, reason, home terminal, steps, waits, outcome | StatusHeader, the strip, StepRail's band, Agent activity, the results' Activity |

Order: 17m (design system) and `jnana-codemode` and the db store first, in parallel; then 17-0, 17g, 17j, 17k; then 17b, 17c, 17d, 17e, 17i, 17l on top of them.

## Parts and owners

| Part | Owner | What |
|---|---|---|
| 17-0 | shell-owner + terminal-owner | Agents' questions leave Jnana (decisions 39 to 43): remove `ask_user` from the tools and the code-mode API, its waiting status, notification, Agent activity entry and pointer (shell-owner); the terminal's question block (terminal-owner). Every confirm stays. `docs/AGENTS.md` drops `ask_user` and `waits_for: "question"` when this is built |
| 17a | shell-owner | Sandbox: `rquickjs` in `crates/app` (agents/code/), limits, interrupt, the bridge from `jnana.*` to the dispatcher, the `.d.ts` and `codemode.search`/`describe` from the tool schemas |
| 17b | shell-owner | The `codemode` tool, `wait` on runs, the answers, paused runs and the session's `code_runs`, the tools offered (decision 8), saved code and its store |
| 17c | shell-owner | Running code status, strip, Agent page group, Stop code run, Preferences line |
| 17d | terminal-owner | The step's agent line "· code run c3, step 4"; Stop on a run cancels the running statement and closes the waiting card |
| 17e | query-owner | Activity grouping by run, and the step rail's run band |
| 17f | db-owner | Activity and history fields `code_run`, `code_step`, `code_sha`, `code_saved` (schema bump); the run records and their pruning with Activity's retention; the limits in the agent prefs |
| 17g | shell-owner | Agent names: `register`, `needs_name`, `name_taken`, the name in the bridge hello, the folder from the peer, the session's name, purpose and folder, `renamed` in the next answer, the name shown everywhere, AgentDetails and Rename…, the first-connection dialog with the name |
| 17h | db-owner | `agent_name` on Activity and history rows (with 17f's schema bump) |
| 17i | terminal-owner + query-owner | The terminal block's agent label, cards and the results' Activity rows show the name and open AgentDetails |
| 17j | shell-owner + db-owner | One agent per connection always on (decision 29): remove the Preferences › Agents switch "One agent per connection" and stop reading `AgentPrefs.one_per_connection` (db-owner retires the field, reading old files without error); keep `connection_busy` as today, with the holder's name. `docs/AGENTS.md` 14i ("Preferences › Agents › One agent per connection … turns the rule off") is updated when this is built |
| 17k | shell-owner | Answers as plain facts: `AnswerFacts` in place of the JSON lines wherever an answer is shown (Agent activity's entries and run heads, the results' Activity detail pane), with Copy exact answer; Phase 16's built Agent activity shows the JSON today |
| 17l | query-owner + shell-owner | Agent work in tabs: the strip's "Code run cN, step N: …" during a run's step (query-owner, file and table tabs); the agent's tint on lines it changed until a save, on filter pills it set, marked rows and pending cells (query-owner); LineDiff on edit_file entries (shell-owner). The three new tools (`open_file` with no path, `open_table`, `delete_file`; decision 44): the tools and their answers (shell-owner), the untitled tab, the table tab held by the agent and the delete card in the file's tab (query-owner) |
| 17m | shell-owner (ds) | The design system additions above, in `crates/ui/src/system/`, each with its headless test and its entry in `no_style_overrides.rs`; built first, so every later part draws only through them |

Root `Cargo.toml` (the orchestrator): `rquickjs` with its `futures` and `macro` features, pinned.

## Entry points

Code mode has no entry point of its own for the user. The canvas board lists where its state shows and where it opens from, on Agent activity's entry points: the terminal block's agent name (Agent activity with that step selected and what the agent was told open, `show_agent_step_answer`), the palette's "Show agent activity", the rail's Agent button, the strip (⋯ › Show on the Agent page, Release…, Stop code run), the status bar pill, the step rail, the results' Activity (⌘J), and Preferences › Agents. Every one of them exists today; only the Preferences lines (saved code, Code runs limits) are new, and, with agent names, AgentDetails (from any agent name or AgentMark) and its Rename…. The first-connection dialog changes to show the registered name. No shortcut or palette command is added, so nothing clashes. Agent work in tabs adds no entry point either: a file or table step's link brings its tab forward, an edit's LineDiff opens the file at those lines, and the proposed delete card and pointer live in the file's tab; ⌘T, the sidebar's tables and File › Open are unchanged.

## Design system additions

New for phase 17, waiting for review. Drawn on the shared-components canvas (`docs/prototype/shared-components/project/`, boards "Code runs" and its light check; one file per component) and copied into the phase 17 canvas, which draws only through them. Rust is not changed yet; these are the proposed APIs for `crates/ui/src/system/`, in its style (meaning and content in, look from `Tone` only). Every new prop defaults to off, so today's uses don't change.

| Component | Kind | Proposed Rust API | Tone use |
|---|---|---|---|
| **RunMark** | new | `RunMark::new(id, tone: Tone).ended(bool)` | 12 × 6 pill in `tone.fg`: filled while the run lives, a 1.5 px ring once ended. Agent running, Warning waiting for you; ended: Success completed, Muted stopped (by you, the agent leaving or Jnana quitting) or released, Warning a limit (memory included), Danger an error. Used by StatusHeader, the strip's chip, the status bar pill and the results' Activity |
| **RunHead** | new | `RunHead::new(id, reason, tone: Tone).ended(bool).meta(text).outcome(text).pointer(PointerRow).time(text).answer(lines).answer_open(bool).selected(bool).on_click(..)` | Sits on the thread line: `Tone::Agent.tint` left border; background `tone.faint` while live, `Tone::Agent.tint` when selected; outcome in `tone.fg`. What the agent was told opens as `AnswerFacts` from an `IconButton` (Message, labelled "What RaviBot was told"). No action: like every log entry it holds no button that acts |
| **AnswerFacts** | new | `AnswerFacts::new(id, agent: &str, answer: &serde_json::Value).caption(Option<text>).on_copy(..)` | Replaces the JSON lines wherever an answer is shown (EventRow's and RunHead's answer, Disclosure's content, the results' Activity detail pane). A bordered box on `bg`: caption "What RaviBot was told" in muted text, an `IconButton` (Copy, `Tone::Muted`, ghost, xsmall) "Copy exact answer" that copies the verbatim JSON, and a `FactList` of the answer's fields in plain words, in the order the agent got them, nothing dropped or invented: labels in sentence case (`not_run` → "Not run", `sqlstate` → "SQLSTATE"); `status` and error codes in words (`connection_busy` → "Connection busy"); `by` as who ("You", "A limit", "Jnana"); `steps` as "7 done, 0 refused, 0 declined, 0 failed" with a "Not done" row when some did not end done; `transaction` as "Open, 1 write, 1,284 rows changed, waiting for your Commit"; lists joined; nested objects as one phrase; numbers grouped. Status takes `Tone::Success` or `Tone::Danger`, errors `Tone::Danger`; SQL, SQLSTATEs, database messages and tool names stay mono. The JSON itself is never drawn; it is reachable only by Copy exact answer and in the Activity export |
| **Disclosure** | changed | the open content is `AnswerFacts` | The toggle reads "What RaviBot was told"; no JSON lines |
| **LineDiff** | new | `LineDiff::new(id, lines: Vec<DiffLine { n: Option<u32>, sign: Added \| Removed \| Context, text }>).more(Option<usize>).on_open(..)` | The lines an agent changed in a file, in mono: added lines on `Tone::Agent.tint` with a 2 px `Tone::Agent` bar (as the tab shows them) and a "+" in `Tone::Agent.fg`; removed lines muted and struck through, with no number; context plain. Line numbers are the file's after the edit. "N more lines" when folded; a click opens the file at those lines |
| **EventRow** | changed | `.diff(LineDiff)` | A full entry for `edit_file` shows its LineDiff under the sentence, in the entry's indent |
| **NumberSetting** | new | `NumberSetting::new(id, label, value, unit).note(text).range(min, max).default_value(v).on_change(..).error(text)` | Wraps the kit `NumberInput`. Note gets "Default X unit."; Reset to default is enabled only off the default. `error` (a value out of range, not saved): the field's border and focus ring in `Tone::Danger`, the message under the note in `Tone::Danger.fg`, `aria-invalid` |
| **AgentDetails** | new | `AgentDetails::new(id, name).program(name, path).folder(Option<path>).purpose(Option<text>).started(DateTime).session(id).holds(text).renaming(bool).rename_error(Option<text>).on_rename(..)` | A kit `Popover` holding an `AgentMark`, a `FactList` and a `Button` "Rename…"; renaming adds a kit `Input` whose border and ring take `Tone::Danger` with the message in `Tone::Danger.fg` when the name breaks the rule, `Tone::Agent` while focused otherwise. Opened from every agent name and AgentMark |
| **StepRail** | changed | `.run(RunBand { start: DateTime, end: Option<DateTime>, waits: Vec<(DateTime, Option<DateTime>)> })` | In-band slots: `Tone::Agent` tint and 2 px bottom line while live, `Tone::Warning` for the slots it waited for you, `Tone::Muted` throughout once ended; the last slot's right edge 2 px live, 1 px ended. Zero-step slots in the band draw no tick |
| **EventRow** | changed | `.in_run(RunPart::Step \| RunPart::Last, live: bool)` | A step on its run's line, 20 px in: `Tone::Agent.line` while live, `Tone::Muted.line` once ended; `Last` ends the line under the row |
| **StatusHeader** | changed | `.run(bool)` (the RunMark in place of the StatusDot, in the status tone) and `.rail_run(RunBand)` passed to its StepRail | As StatusHeader today; Running code uses `Tone::Agent` with the action "Stop code run"; waiting for your OK uses `Tone::Warning`, its line a link to where it waits, no action |

Not added: a switch row for Preferences' existing switches (kit `Switch`, drawn as context). If Preferences rows join the system, NumberSetting and a SwitchSetting should share one row shape.

The shared-components canvas is published as "Jnana: shared components" (https://claude.ai/artifact/BPKEPBqNgDhrE9V1iN4uGG).

## Tests

- Sandbox: no network, files or timers; memory and code-time limits; the interrupt stops a busy loop.
- Every `jnana.*` call makes the same block, gate and Activity row as the direct tool (one test per gate).
- Answers: a refused step, a declined card, a stop while waiting, a run that leaves a transaction open, `paused` then `wait`, a run ended by Release, by the agent leaving (stopped at once), by Jnana quitting (`by: "jnana"` after restart) and by the memory limit (`by: "limit"`).
- Every row a code run made resolves through `code_sha` to the code that ran it, including inside saved code, and after Clear.
- A changed limit applies to the next run, not to one that is running.
- The live suite runs one code run per engine with a write behind Run it.
- Agent names: a tool before `register` answers `needs_name` and runs nothing; the rule (`bad_args`); `name_taken` for a live session and for one in its resume grace, with a free suggestion; `register` twice; `resume` keeps the name; a user rename reaches the next answer once; rows keep the name they were made under; the folder read from the peer (and "not known" when it can't be).

## Open questions

O1 (a way back to all the tools) was answered no, and O2 (limits) as settings (decisions 8 and 10). The canvas's open items and proposed notes were answered on 11 Dec (decisions 11 to 30), and agent names were added the same day (decisions 31 to 38).

- O3 (the three tools in tabs) was answered yes on 11 Dec (decision 44). No question is open.

## Built differently from the design

What the code does where it differs from the text above (the code is the reference):

- **`told(agent, &Value)`, not `answer(lines)`.** AnswerFacts takes the agent's name and the answer's JSON and builds the plain facts itself (`AnswerText` in `crates/ui/src/system/answer_facts.rs`); RunHead and EventRow no longer take the answer as lines.
- **AgentDetails opens on click only,** from the agent's name or AgentMark, not on hover after a delay.
- **No `aria-invalid`.** NumberSetting and AgentDetails' rename field show the error in the field's accessible name (and the red message under it), because the kit's inputs have no such attribute.
- **Fetch more logs under the agent's name only via `agent_fetch_more`.** An agent's fetch-more of a block's rows is its step; the user's own clicks on Fetch more stay the user's, under their own name.
- **No UI entry point for the Activity export yet.** `agents/code/export.rs` writes the export (the verbatim answers and the code reference), but nothing in the app opens it. It needs a mockup first (CLAUDE.md: mockups before product).
- **`by` has four words,** not five: `user`, `agent`, `limit`, `jnana`. A run ended because the user released the connection answers `by: "user"` with a message that says so; Activity names it "Ended: you released the connection".
- **`wait` on a run takes `wait_s`** (default 120), like `codemode`; `wait` on an async request still takes `wait_ms`.
- **Saved code has two more functions,** `codemode.get(name)` and `codemode.remove(name)`, besides save, run and list.

## Still open

- **AGENTS.md** is updated for 17-0, 17g, 17j and the three new tools (done with this status).
- **Live QA, 12 Dec (macOS, Jnana.app 0.1.0-alpha.14, Postgres 16):** an agent (QaBot) drove code mode over MCP, runs c1 to c7. Held: `needs_name`, the name rule and no self-rename, the seven offered tools, `codemode.search`, logs, `paused`, `busy`, `wait { run }`, `stop { run }`, a DO block waiting for the user's Run it, SQLSTATE and position on errors. Found and fixed on branch `phase17/qa-fixes`:
  1. A step that needs a dialog (agent mode, allowing the client) did not wait: open_terminal's `needs_user` came back to the code as a value and the run went on without a terminal. It now waits inside the run as `approval`, `card: "dialog"`, and asks again until the user answers or the run ends.
  2. A refused statement (`\c` in an agent's terminal) counted `failed`; it counts `refused`.
  3. `wait` required `request` in its schema, so a strict client refused `wait { run }`; in code mode neither is required alone (and `wait_s` is listed).
  4. A Stop by the agent left `cancelled_by: "user"` on the cancelled statement, and counted it `failed` while `not_run` listed it; it now says who ended the run and counts `not_run`.
  5. The cancelled statement's history row lost `code_run` and `code_step` (the run's end cleared the session's step before the cancel finished).
  6. `not_done` gave only the run's step, while blocks carry the Agent page's; it now has `page_step` as well.
- **Live retest, 12 Dec (debug build of the branch, runs c8 to c32, agents QaBot and Qa2Bot):** fixes 1, 2 and 4 to 6 held live (3 by unit test: the MCP bridge was the installed app's). Held as well: the 30 s code time and 64 MB memory limits (`stopped`, `by: "limit"`), `JnanaError` codes for tool errors, the 100 KB result cap with `result_note`, saved code (save, list, run, get, remove, `no_file`), `open_table`, two DO blocks (Run it ran, Don't run wrote nothing), `ask_to_run` run by the user, a delete card's Don't delete, `wait_transaction` after the user's ROLLBACK and after the automatic rollback (`transaction_lost`). Found and fixed:
  7. A Don't run (or Don't delete) and a refused statement came back to the code as plain values (a declined `run` with no `blocks`), not thrown as this phase says. They throw `JnanaError` `declined` / `refused`, the answer as its `data`; a delete card's no says Don't delete and the file kept.
  8. `open_file` with `text` but no `path` dropped the text and opened an empty untitled tab; it is refused (`bad_args`, hint: give `path`, or `edit_file` after).
  9. Saved code that calls `codemode.save` under its own name, run through `codemode.run`, replaced itself with the calling run's code; saving under a name the run has run is refused.
  10. `open_table` said `truncated: false` for 100 of 250 rows: the grid's flag is only the row cap; the paging line's "more rows" counts now.
  11. With Confirm commits off, `wait_transaction` told the agent the user was asked to Commit or Roll back, but no Commit bar showed. The bar shows whenever an agent waits; and (the user's call) it sits under the transaction's last row, not the BEGIN that opened it.
  12. Not code mode: a connection found with no password was saved as Ask each time, and Jnana asked for a password on every open although the server (local trust) needs none. A sign-in try with no password that works now stops the prompt (the connection keeps "no password"); found connections on this computer still asking get one such try per run.
- Still to run on Phase 17: the workspace suite, live databases on MariaDB and Oracle, visual regression, and the app QA of what only shows on screen (Running code status and strips, the Agent page's run groups, AnswerFacts in Activity, AgentDetails and Rename…, the Code runs limits in Preferences).
