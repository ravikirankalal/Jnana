# Phase 9: agent mode

Phase 8 gave agents (Claude Code over MCP) terminal tabs of their own. Phase 9 turns that into **agent mode**: the user and the agent work on one connection together, in the app's own tabs, and the user can see everything the agent does.

Approved design: the canvas "Jnana phase 9: agent mode" (https://claude.ai/artifact/XFeeUgMctYhXa7hYv5znj4), project owner, 5 Dec 2026. The boards and their sources are in `docs/prototype/phase9/`.

## Decisions (project owner, 5 Dec)

1. **Agent mode is a mode of one connection, not a tab kind.**
   - It is on or off per connection, for this run of Jnana. It is not saved, and every launch starts with it off.
   - While it is on:
     - the connection's tab shows the bot in place of its status dot;
     - the connection bar has an **Agent mode** switch;
     - the rail gains an **Agent** page under Database and Files.
2. **An agent works only on connections in agent mode.**
   - The first time it asks for a connection that is off, the user gets the dialog "Claude Code wants to work on shop-dev" with **Turn on agent mode** or **Not now**.
   - Turning the mode off:
     - stops what the agent is running;
     - ends its pending asks and questions;
     - turns its terminals into ordinary terminals.
   - Access per environment (phase 8) still applies on top.
3. **The Agent page is the agent's own page** in the side panel, like Files. It has:
   - **Status:** working, idle, waiting for you, or just connected, with a one-line subtitle and **Stop**.
   - **Activity:**
     - The steps, numbered, each with what happened, its reason, and the outcome.
     - The user's own runs on that connection are listed too, unnumbered. The header says "by who ran it".
     - The agent never works in a background tab: every step that acts in a tab (run, ask to run, annotate, ask, stop) first brings that tab, and its connection, to the front. There is no switch to turn this off (the user's rule).
     - Selecting a step brings up its tab and scrolls to its block.
4. **The terminal follows phase 6 exactly.**
   - Pills + `❯`, with the live prompt inline after the last block. The view scrolls past the end.
   - Past blocks are dim and compact.
   - **The user can always type in a terminal the agent works in.** The user's prompt is never taken over, with one exception: ask to run (decision 7).
5. **Four kinds of run** are named on every block, in Activity and in ⌃R history search:

   | Kind | Header | Rail |
   |---|---|---|
   | You | person icon, **You** | none |
   | Claude Code | bot icon, **Claude Code** · reason · Step chip | solid primary |
   | You, assisted by Claude Code | both icons · what it did · Step chip | dashed primary |
   | Jnana | app mark, **Jnana** · why (e.g. "from your change in Terminal settings") | neutral |

   In a terminal that no agent has worked in, blocks look as they do today: no headers and no rails.
6. **The agent has its own input line.**
   - It appears above the user's prompt, labelled with a "Claude Code" pill and a primary `❯`. The agent's next statement shows there for a moment before it runs.
   - The agent uses the same history as the user: ↑ / ⌃R recall. A recalled statement shows "⌃R from history · <kind>".
7. **Ask to run.**
   - The agent puts a statement in the user's prompt. Above it is a calm block, drawn as the run it will become (both icons, dashed rail, a hollow yellow ring): "For you to run · reason", a muted line of guidance, **Don't run** and a blue **Run ↵**. The prompt line shows a yellow "Waiting for you" (owner, 5 Dec: no alert box).
   - Anything the user had typed is pushed to ↑ history first.
   - The user may edit before running. The run is "You, assisted by Claude Code". The agent's access doesn't apply to it, because the user runs it.
8. **Results the agent explains.**
   - The agent can highlight result rows and add a note under a block. The note is a primary left rule and plain text, not a card.
9. **Questions.**
   - The agent can ask a question, with options and "Something else". It is a block in the agent's terminal (its solid rail, a hollow yellow ring while it waits), answered with Answer ↵ (↵ at an empty prompt) or Skip; the prompt line shows a yellow "Waiting for you". The Agent page shows only the waiting status.
   - Jnana comes to the front when an agent needs the user. Preferences › Agents › Bring Jnana to the front: when an agent needs you (default), whenever it asks, or never. Never while a dialog is open.
10. **No "Open in a query tab" button** on refused writes (owner, 5 Dec). The block's message explains the refusal.

## Safety model

The agent's terminal session is shared: the user types in it too.
- An agent's own run (`RunBy::Agent`) carries the agent's access. The user's runs carry none.
- **The gate:** `UserSession::set_runner(Runner)` is called before each run. `mode()` adds the agent's read-only flag only while the runner is `Agent`.
- **The server:**
  - The dial is no longer opened read-only for an agent. Instead, the session switches the server's read-only state when the runner changes:
    - Postgres: `SET SESSION CHARACTERISTICS AS TRANSACTION READ ONLY` / `READ WRITE`.
    - MySQL / MariaDB: `SET SESSION TRANSACTION READ ONLY` / `READ WRITE`.
    - Oracle: none (the gate refuses, as in phase 8).
  - The switch is sent only while no transaction is open. It is sent again after a reconnect.
- **Open transactions:** a read-only agent's run is refused while the user has a transaction open in that terminal: "You have a transaction open in this terminal. Commit or roll it back first; the agent waits until then." This way the agent never joins the user's writes.
- **Assisted runs** are the user's (runner `User`), so they pass the same gate as anything the user types, including Production confirmations.

## MCP tools (contracts)

Every tool returns JSON. Errors are `{ "error": { "code", "message", "hint" } }` (structured errors). Tools that act need `reason` (≤300 chars), and the reason is shown to the user.

| Tool | Args | Returns | Batch |
|---|---|---|---|
| `list_connections` | – | name, id, engine, database, environment, access, `agent_mode` | 9a |
| `open_terminal` | `connection`, `reason` | asks to turn on agent mode if off; terminal id/title, prompt | 9a |
| `list_tabs` | – | the agent's terminals, and the user's own terminals on connections in agent mode (`opened_by`, `can_run`) | 9a |
| `run` | `sql`, `reason`, `terminal?`, `from_history?`, `wait_ms?`, `preview_ms?` (default 150, max 3000) | new blocks with typed results (see below), `step` | 9a |
| `batch` | `steps[]` of `{tool, args}` (≤50, no nesting), `stop_on_error?` (default true; a statement that fails or is refused fails its step) | each step's result in order | 9a |
| `ask_to_run` | `sql`, `reason`, `terminal?`, `wait_ms?` | `ran` / `declined` / `waiting`, with the SQL as run, `edited` (changed beyond spacing; the `-- jnana:` name line alone isn't an edit) and the blocks. After `waiting`, the same `sql` again keeps waiting on that ask (or returns what the user did meanwhile) | 9a |
| `annotate` | `terminal?`, `block` (id or `"last"`), `rows?` (0-based), `note?` | ok. Any block, the user's runs included, in the agent's terminals or the user's own terminals on connections in agent mode; in 9b also query tabs' results | 9a |
| `ask_user` | `question`, `options[]` (`label`, `detail?`), `allow_other?`, `wait_ms?` | `answered` with the answer, `skipped`, or `waiting`. The question stays after `waiting`: the same question again keeps waiting on it (or returns the answer given meanwhile); a different one replaces it (Activity marks the old step "replaced by a new question") | 9a |
| `history_search` | `query?`, `by?` (`you`, `agent`, `assisted`, `jnana`), `limit?` | the terminal's shared history, newest first, with kind and age | 9a |
| `read_terminal` | `terminal?`, `since_block?` | blocks, including the user's, each with `by`; also the user's own terminals on connections in agent mode | 9a |
| `bring_to_front` | `reason` | `in_front` (follows the preference); when false, `why_not` (the preference, or an open dialog) | 9a |
| `stop` | `terminal?` | ok | 9a |
| `recent_runs` | (phase 8) | unchanged | – |
| `describe`, `search_objects` | object / text (`search_objects` without text lists every table and view, at most 50) | columns, keys, indexes; matches | 9b |
| `explain`, `dry_run` | `sql`, `reason` | the plan; the rows a write would touch, then rolled back | 9b |
| `open_file` | `path` (in the connection's Jnana folder), `text?` (creates), or `file` (a query, scratch or table tab the user has open), `reason` | a query tab in front with the agent's strip ("Claude Code is working in this file with you"); its id and numbered text | 9b |
| `read_file` | `file?` | numbered text, unsaved changes included; the agent's files or any on a connection in agent mode | 9b |
| `edit_file` | `file?`, `start_line`, `end_line?`, `text`, `reason` | the lines are scrolled to and selected first (350 ms), then replaced through the editor: one ⌘Z undoes it, and the new lines stay selected | 9b |
| `save_file` | `file?` | saved | 9b |
| `run_file` | `file?`, `statement?`, `reason` | scrolls to and selects what runs, then runs as Run file would, confirmations included; read and write access; with ask_writes, reads only (writes go through run, which asks the user). Messages and the first 50 rows as TSV | 9b |
| `show_as` | `terminal?`, `block` (id or `"last"`), `as` (table, csv, tsv, raw, json, summary) | the block switches in place (a Show as bar, Copy; the user switches back from the bar or the block's ⋯ › Show as); the result in that form. The agent's terminals or the user's | 9b-3 |
| `export` | `sql` or `block`, `format` (csv, tsv), `name?`, `reason` | runs the query again in the agent's terminal and writes every row to `<Jnana folder>/exports/<name>_<date>.<ext>` with a header (the `\copy … to` path, on every engine); the path and size. JSON, SQL inserts and Excel exports come later | 9b-3 |
| `table_query` | `file` (a table tab), `filters?` [{column, op, value, value2?}], `any?`, `sort?` [{column, desc}], `limit?`, `reason` | the tab's own table query changes (its pills) and runs; the first 50 rows. A tab showing the user's own statement shows the table's rows first | 9c |
| `table_read` | `file`, `max_rows?` | rows as shown (0-based), SQL, unsaved changes | 9c |
| `table_mark` | `file`, `rows`, `note?` | rows tinted, the note under the grid; gone when the table query runs again | 9c |
| `table_edit` | `file`, `cells` [{row, column, value}] | edit mode on, the cells changed as unsaved edits, like the user's; read and write, or ask_writes (the edits wait for Review either way) | 9c |
| `table_review` | `file` | opens Review: the user applies the changes in one transaction, or not. The board's "saves when you pause" was not built: the agent never writes a table tab's rows itself | 9c |

**Results built for agents (9a for `run`):** each block in the result carries:
- `by`, `status`, `elapsed_ms` and `output`, the text capped at 200 lines with `truncated: true` when it is cut;
- `error` (code, message) when it failed.

Typed columns/rows and summary mode come in 9b with `describe`.

## Speed

The user asked that agent work be as fast and as visible as possible:
- `run` shows the input in the agent's line for `preview_ms` (150 ms by default) before running, so the user sees it without the agent waiting long.
- Tools poll their tab every 20 ms.
- `batch` scripts several steps in one call (one round trip); each step is still a numbered step on the Agent page, with its reason.
- `annotate` takes `block: "last"`, so a run and its note can be one batch.

## Batches

- **9a: agent mode and the shared terminal** (this branch):
  - mode registry;
  - TurnOn dialog, connection tab icon and connection-bar switch;
  - the Agent rail page (status, activity);
  - steps;
  - run kinds on blocks, the agent's input line, ask to run, annotate, history kinds and ⌃R filter;
  - the tools above marked 9a.
- **9b: query tabs, files and results** (formats and notes apply to the user's results as to the agent's): files, co-editing, the results panel's Step chip, formats and export, `describe` / `search_objects` / `explain` / `dry_run`, typed results.
- **9c: table tab** (compare_schema dropped at the user's request), and running in terminals the user opened (reading and annotating them came in 9a, at the user's request).

## Code layout (single responsibility)

| Path | Responsibility |
|---|---|
| `crates/db/src/user.rs` | `Runner` and `set_runner`; read-only per run (gate + server switch); `agent_must_wait` |
| `crates/db/src/agents.rs` | `BringToFront` preference |
| `crates/terminal/src/block.rs` | `RunBy`, `BlockAgent { reason, step, from_history }`, `highlight` and `note` on `Block` (serde-defaulted, so phase 8 files load) |
| `crates/terminal/src/search.rs` | ⌃R rows carry their kind; the kind filter chips (only in terminals an agent worked in) |
| `crates/terminal/src/tab/collab.rs` | Working together in a terminal: agent mode, `run_for_agent`, the agent's line, ask to run / `answer_ask`, run stamping, `annotate`, shared history |
| `crates/terminal/src/tab/question.rs` | The agent's question in the terminal: options, Something else, the answer |
| `crates/terminal/src/tab/view.rs` | Block header and rail per kind, the agent's line, the ask card, highlights and note |
| `crates/app/src/agent_mode.rs` | `AgentMode`: which connections are on (runtime only) |
| `crates/app/src/agent_steps.rs` | `AgentSteps`: per connection, the numbered steps and the user's runs; state |
| `crates/app/src/agents/turn_on.rs` | The TurnOn dialog (waits for the user's answer) |
| `crates/app/src/agents/tools.rs` | Phase 8 tools and `run` (thin: validate, call the tab, shape the JSON) |
| `crates/app/src/agents/collab_tools.rs` | Phase 9 tools: `batch`, `list_tabs`, `ask_to_run`, `annotate`, `ask_user`, `history_search`, `bring_to_front` |
| `crates/app/src/workspace/agent_ui.rs` | The Agent rail page (renders `AgentSteps`; no logic of its own), `show_agent_tab` (the agent's tab always in front), the connection-tab bot |

**Sidebar in agent mode.** On a connection in agent mode the sidebar shows the Agent page by default, whatever tab is in front (terminal, query or table tab). Choosing Database or Scripts on the rail keeps that choice for the connection until agent mode goes off.

**Ask before writes (issue #85).** With access `ask_writes`, `run` in the agent's own terminal checks the input (`TerminalTab::check_writes`): a write is dry-run first (a visible block, rolled back), then waits on a card in the terminal (`ask_approval`) for Run it or Don't run (Esc), 10 minutes at most. On Production Run it needs the connection's name. `run` answers `status`: `approved` (it ran; the blocks follow), `declined` or `no_answer` (nothing ran). No dry run for DDL on MySQL and Oracle, files it runs, or while a transaction is open; the card says why.

**Dry run look, Production two-step, Always allow (boards "A dry run never looks like a run" and "On Production: one click to try it, the name to run it").** `BlockAgent` gains `dry_run` and `approved`; `TerminalTab::mark_next_run(RunMark)` stamps the next agent block. The card has two kinds (`ApprovalKind::DryRun` and `Real { commits }`); answers stay as lines (`AnswerLine`). On Production the DryRun card (a click) comes first, then the Real card with the typed name; approved runs append `COMMIT;` when the profile confirms commits and no transaction was open. Read and write also dry-runs every write first (`dry_run_failed` stops it) and marks the run "without asking". Off Production the Real card offers Always allow (`ApprovalAnswer::RunAlways`), which stores `AgentPrefs.per_connection[id] = ReadWrite`; `access_to` ignores overrides on Production. Preferences › Agents lists overrides with Reset.

**Running in the user's terminals (9c).** `run` (and `batch`, `explain`, `dry_run` through it) takes a terminal the user opened on a connection in agent mode, by id or title, when the agent's access there is read and write; its blocks say the agent ran them, with its reason and step. The user's session carries no agent access, so a read-only agent can't run there: it runs in its own terminal or asks the user (`ask_to_run`). `list_tabs` says `can_run` per terminal.
