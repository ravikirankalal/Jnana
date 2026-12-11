# Phase 17: code mode

Today an agent works Jnana through 39 MCP tools, one round trip each, and every answer passes through its context even when it needs one number from it. Code mode gives the agent one tool, `codemode`. The agent writes a short JavaScript function against a `jnana.*` API that has the same tools. Jnana runs it in a sandbox inside the app and sends back only what the function returns.

The pattern is Cloudflare's Code Mode (https://developers.cloudflare.com/agents/tools/codemode/). Jnana keeps its contract, so an agent that knows it feels at home: one `codemode` tool taking `{ code }`, `codemode.search` and `codemode.describe` to find the API, and the answer `completed`, `paused` or `error`. The runtime is Jnana's own, because Cloudflare's runs only on Workers.

Status: **design** (10 Dec 2026; renumbered from 16 on 11 Dec, after Phase 16 became agent activity and the design system). The decisions below are the project owner's. Canvas "Jnana phase 17: code mode" (https://claude.ai/artifact/53VCGdh5s7CyFd4tvFiXGA, source in `docs/prototype/phase17-codemode/project/`), redrawn on 11 Dec on the design system (`docs/PHASE16.md`, `crates/ui/src/system`) and on Agent activity's layout, with the system's additions below waiting for review; reviewed the same day for coverage (its "Every scenario" page maps every scenario of a run to a board, and draws the ones that were missing) and consistency; not yet approved; nothing is built yet.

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

## What the agent sees

### Tools offered

`tools/list` holds:

| Tool | Why it stays direct |
|---|---|
| `codemode` | The way to do everything else |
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
- `ask_user` and `ask_to_run` work in code and pause it until the user answers.

### Answers

```
{ status: "completed", run: "c3", result, logs?, steps }
{ status: "paused",    run: "c3", pending: [{ step, tool, waits_for: "approval"|"question"|"commit", request }], steps }
{ status: "error",     run: "c3", error, logs?, steps, not_run }
{ status: "stopped",   run: "c3", by: "user"|"agent"|"limit", logs?, steps, not_run }
```

- `steps` counts what happened: `{ done, refused, declined, failed }`, and lists each step that did not end `done` with its tool, block and error. It is never silent about a step.
- `not_run` says plainly what did not happen: the step that was waiting when the run ended ("Run it card for UPDATE orders… was cancelled, nothing ran") and that the code after it did not run.
- `result` is cut over 100 KB with a note saying so, as long output is today.
- A transaction the run left open is in `transaction`, as on `run` (`next: "wait_transaction"`). Ending the run never commits or rolls back by itself.

### Paused runs (decision 3)

- When a step needs the user (an approval card, `ask_user`, a Commit) the code waits inside the app. If the call's `wait_s` passes first, the agent gets `paused`; the run stays alive.
- `wait({ run: "c3" })` waits again and answers like `codemode`.
- A run lasts as long as the agent's session. If the agent leaves and its hold frees, is released, or Jnana quits, the run ends `stopped` and the step that waited is cancelled (its card closes, "Cancelled: the agent's code run ended"). The agent learns it on `resume` or its next call.
- One run at a time per agent session. A second `codemode` while one is alive answers `busy` with the hint "wait for run c3, or stop it".

### Limits

The first four are settings in Preferences › Agents › Code runs (decision 10); the values are the defaults. A run takes the values in force when it starts. The limit hit is named in the answer's `message` with its value.

| Limit | Default | When reached |
|---|---|---|
| Code time | 30 s of JavaScript running, not counting waits for the database or the user | `stopped`, `by: "limit"` |
| Whole run | 30 min while the agent is present | `stopped`, `by: "limit"` |
| Memory | 64 MB, a ceiling on the run's JavaScript heap, not a reservation (a typical run uses a few MB); setting range 16 to 256 MB | `error` |
| Steps | 200 calls of `jnana.*` | `stopped`, `by: "limit"`; the hint suggests splitting the work |
| Network, files, processes, timers | none, not a setting: QuickJS has no such API and Jnana adds none | — |

Disk is not a setting: code can't write files. What Jnana itself stores for code mode is small and bounded by fixed caps:

- Saved code: at most 64 KB each and 200 pieces. Over that, `codemode.save` throws with a hint to replace or drop older code (the agent can save under an existing name).
- Run records: one file per distinct code (by hash, so a run repeated 100 times is stored once), at most 64 KB each, pruned with Activity's retention.

## What the user sees (decision 6)

A code run is never shown as code. It is shown as what it is to the user: the agent working in one go, with every statement visible.

- **Status.** The agent status (14r) gains **Running code**. It holds for the whole run, between steps too, even while the agent itself is not calling (paused). Waiting for you still takes priority while a card or question of the run is open, and names what it waits for: "Waiting for your OK · code run", "Waiting for your answer · code run" (and, once a run has ended with its transaction open, "Waiting for your Commit" as today). The chip shows the steps so far: "Running code · 7 steps".
- **Strip.** The agent's strip reads "Running code: <reason>" with the step count and how long it has run. Its Stop says **Stop code run**.
- **Step rail (the live graph).** A code run draws as one band across the slots it covers, from start to end. Its steps are ticks on the band. Slots where it waited for the user take the waiting colour. A paused run's band keeps growing while it lives, so a quiet run never looks idle.
- **Agent page.** The header shows the run's state and reason. Its steps are grouped under the reason, in order, each a normal step row linking to its block. Stop code run sits on the group. (The redraw on Agent activity proposes otherwise, not yet decided: the log holds no button that acts, so Stop code run is the header's action and the strip's, and the run's head only selects and opens its exact answer.)
- **Terminal.** Steps are ordinary agent blocks. Each one's agent line ends "· code run c3, step 4".
- **Activity.** Rows of one run are grouped under the reason, with a count and the outcome (Completed, Stopped by you, Stopped at a limit, Error).
- **Stop.** One confirmation-free click, as today. The statement that is running is cancelled, a waiting card closes, and the group says "Stopped by you · 7 done, the rest not run".
- **Preferences › Agents.**
  - "Agents saved 4 pieces of code for reuse · Clear" (decision 5). Shown only when there is any. Clear asks once, then deletes all of it.
  - **Code runs**: the four limits (decision 10), each a number field with its unit and a Reset to default.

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

## How it works

```
agent ──MCP── jnana --mcp ──agent.sock── Jnana
                                          └─ code run (QuickJS, its own thread)
                                               └─ jnana.* ──> the same tool dispatcher as MCP calls
```

- The sandbox runs on its own thread with QuickJS's memory limit and interrupt handler. The interrupt is how Stop and the code-time limit end JavaScript that loops.
- `jnana.*` functions are host functions returning promises. Each call goes to the existing dispatcher with the agent's session, the reason, and the run and step ids, so every gate, block and Activity row is exactly the one a direct call makes.
- A run is an entry in the agent session (`code_runs`), with its id, home terminal, reason, state (running, waiting, ended), steps and timestamps. The status, the strip, the rail and Activity read it.

## Parts and owners

| Part | Owner | What |
|---|---|---|
| 16a | shell-owner | Sandbox: `rquickjs` in `crates/app` (agents/code/), limits, interrupt, the bridge from `jnana.*` to the dispatcher, the `.d.ts` and `codemode.search`/`describe` from the tool schemas |
| 16b | shell-owner | The `codemode` tool, `wait` on runs, the answers, paused runs and the session's `code_runs`, the tools offered (decision 8), saved code and its store |
| 16c | shell-owner | Running code status, strip, Agent page group, Stop code run, Preferences line |
| 16d | terminal-owner | The step's agent line "· code run c3, step 4"; Stop on a run cancels the running statement and closes the waiting card |
| 16e | query-owner | Activity grouping by run, and the step rail's run band |
| 16f | db-owner | Activity and history fields `code_run`, `code_step`, `code_sha`, `code_saved` (schema bump); the run records and their pruning with Activity's retention; the limits in the agent prefs |

Root `Cargo.toml` (the orchestrator): `rquickjs` with its `futures` and `macro` features, pinned.

## Entry points

Code mode has no entry point of its own for the user. The canvas board lists where its state shows and where it opens from, on Agent activity's entry points: the terminal block's agent name (Agent activity with that step selected and its exact answer open, `show_agent_step_answer`), the palette's "Show agent activity", the rail's Agent button, the strip (⋯ › Show on the Agent page, Release…, Stop code run), the status bar pill, the step rail, the results' Activity (⌘J), and Preferences › Agents. Every one of them exists today; only the Preferences lines (saved code, Code runs limits) are new. No shortcut or palette command is added, so nothing clashes.

## Design system additions

New for phase 17, waiting for review. Drawn on the shared-components canvas (`docs/prototype/shared-components/project/`, boards "Code runs" and its light check; one file per component) and copied into the phase 17 canvas, which draws only through them. Rust is not changed yet; these are the proposed APIs for `crates/ui/src/system/`, in its style (meaning and content in, look from `Tone` only). Every new prop defaults to off, so today's uses don't change.

| Component | Kind | Proposed Rust API | Tone use |
|---|---|---|---|
| **RunMark** | new | `RunMark::new(id, tone: Tone).ended(bool)` | 12 × 6 pill in `tone.fg`: filled while the run lives, a 1.5 px ring once ended. Agent running, Warning waiting for you; ended: Success completed, Muted stopped or released, Warning a limit, Danger an error. Used by StatusHeader, the strip's chip, the status bar pill and the results' Activity |
| **RunHead** | new | `RunHead::new(id, reason, tone: Tone).ended(bool).meta(text).outcome(text).pointer(PointerRow).time(text).answer(lines).answer_open(bool).selected(bool).on_click(..)` | Sits on the thread line: `Tone::Agent.tint` left border; background `tone.faint` while live, `Tone::Agent.tint` when selected; outcome in `tone.fg`. The exact answer opens through `Disclosure` (trigger external) from an `IconButton` (Braces). No action: like every log entry it holds no button that acts |
| **NumberSetting** | new | `NumberSetting::new(id, label, value, unit).note(text).range(min, max).default_value(v).on_change(..).error(text)` | Wraps the kit `NumberInput`. Note gets "Default X unit."; Reset to default is enabled only off the default. `error` (a value out of range, not saved): the field's border and focus ring in `Tone::Danger`, the message under the note in `Tone::Danger.fg`, `aria-invalid` |
| **StepRail** | changed | `.run(RunBand { start: DateTime, end: Option<DateTime>, waits: Vec<(DateTime, Option<DateTime>)> })` | In-band slots: `Tone::Agent` tint and 2 px bottom line while live, `Tone::Warning` for the slots it waited for you, `Tone::Muted` throughout once ended; the last slot's right edge 2 px live, 1 px ended. Zero-step slots in the band draw no tick |
| **EventRow** | changed | `.in_run(RunPart::Step \| RunPart::Last, live: bool)` | A step on its run's line, 20 px in: `Tone::Agent.line` while live, `Tone::Muted.line` once ended; `Last` ends the line under the row |
| **StatusHeader** | changed | `.run(bool)` (the RunMark in place of the StatusDot, in the status tone) and `.rail_run(RunBand)` passed to its StepRail | As StatusHeader today; Running code uses `Tone::Agent` with the action "Stop code run"; waiting for your OK uses `Tone::Warning`, its line a link to where it waits, no action |

Not added: a switch row for Preferences' existing switches (kit `Switch`, drawn as context). If Preferences rows join the system, NumberSetting and a SwitchSetting should share one row shape.

The shared-components canvas has no published link recorded; its owner session republishes it.

## Tests

- Sandbox: no network, files or timers; memory and code-time limits; the interrupt stops a busy loop.
- Every `jnana.*` call makes the same block, gate and Activity row as the direct tool (one test per gate).
- Answers: a refused step, a declined card, a stop while waiting, a run that leaves a transaction open, `paused` then `wait`, a run ended by Release.
- Every row a code run made resolves through `code_sha` to the code that ran it, including inside saved code, and after Clear.
- A changed limit applies to the next run, not to one that is running.
- The live suite runs one code run per engine with a write behind Run it.

## Open questions

None. O1 (a way back to all the tools) was answered no, and O2 (limits) as settings (decisions 8 and 10).
