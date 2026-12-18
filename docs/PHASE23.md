# Phase 23: the query tab

The query tab becomes consistent with the table tab, and an agent's work in a
query file becomes as visible as its work in a terminal.

The first phase drawn with Rust boards (`crates/mocks`) instead of canvases.

## Scope

1. **Query files, both hands.** Create, edit, delete, and move between folders
   — the user and an agent can each do all of it.
2. **Running, both hands.** One statement or the whole file, user or agent.
3. **The query tab's activity.** The Messages destination goes away; activity
   docks in the lower pane with its toggle at the bottom right, exactly as the
   table tab does it, and shows **this tab's** runs only.
4. **The terminal's conventions.** The same wording and the same truths the
   terminal gained in #137.

Out of scope, by the user's instruction: **the sidebar Agent panel stays per
connection and is not touched.**

## What already exists

Agent tools: `open_file` (creates when missing), `read_file`, `edit_file`,
`save_file`, `run_file` (one statement or the whole file), `delete_file`,
`release_file`, `open_table`.

Scripts panel: New script, New folder, Rename (F2), Move to Trash (⌘⌫)
(`crates/scripts/src/view.rs`).

The table tab's pattern, which the query tab adopts: a paging line whose right
end carries the Activity toggle, the panel docked between the grid and that
line via `jnana_ui::docked_split`, and what the server said shown under each
run's row (`crates/query/src/tab/table_tab.rs`, Q22-7).

## Gaps and defects

Found by reading and by QA Run 23 (headless; the screen was locked, so the
Agent panel and the strip were read from code, not from a rendered frame —
**confirm both on screen before closing the phase**).

| # | What | Where |
|---|---|---|
| 1 | No `move_file` / `rename_file` tool: the agent cannot do what the user can | `crates/app/src/agents/file_tools.rs` |
| 2 | No "Move to…" for the user either, only Rename within a folder | `crates/scripts/src/view.rs` |
| 3 | `release_file` writes **no row anywhere** and carries no step number: an agent lets go of the user's file and nothing says so, where a terminal logs "{name} left" | `file_tools.rs`, `agent_steps.rs` |
| 4 | One whole-file run recorded its three statements as `named_by` user, "Qa32Bot client" and Qa32Bot — three authors for one run, and the raw MCP client name leaking into a stored field, though the agent was told `named_by: "agent"` for all three | `history.db`, the run path |
| 5 | The query tab keeps no history: the strip above the editor is overwritten by each step and cleared on release | `crates/query/src/tab/agent_ui.rs` |

Defect 4 is the same class as the client-name leak fixed for terminals in
#137.

## Components added to the library

Extracted from code that exists today, not invented, so the two tabs share one
piece rather than resembling each other:

- **BottomLine** — the paging line, with an end slot for the Activity toggle.
  (May turn out to be `results_ui` grown an end slot; shell-owner to decide.)
- **ActivityRunRow** — a run, with the server's own words folded underneath.
  The load-bearing one: it is what lets Messages disappear without anything
  being lost.
- **AgentStrip** — the strip above the editor.
- **FolderPicker** — the destination picker "Move to…" opens.

Refused: `GridPreview` and `SqlPreview`. They would be static stand-ins for the
live grid entity and the kit's live editor — components **the real screen would
never use**, so a board built on them proves nothing and is free to drift. The
rule this sets: *a component enters the library only if the real screen will use
it*; a board shows a plainly-marked placeholder instead.

### Adoption is a condition of the phase, not a tidy-up

A component may land before the screen adopts it, but the phase is not done
until the real screen uses it. A component only the boards use is the very
thing the rule forbids — it is free to drift from the app from the day it is
written. So these are owed, and **any of the four still unadopted when the
phase closes is deleted, not kept**:

- `render_below` is rewritten to build `BottomLine`, and the query tab calls
  `results_ui.render_below(Some(toggle))` (query-owner). `ResultsControls` is
  already shared by both tabs and `render_below` already takes an end slot —
  the query tab simply never calls it and draws its own footer instead
  (`tab.rs` around 3314–3335). Without this rewrite `BottomLine` is a
  board-only prop and must go.
- Activity's `render_row` wraps its `QueryRow` in `ActivityRunRow`
  (query-owner).
- The query tab's strip uses `AgentStrip`, dropping its local `released_text`
  (query-owner).
- Scripts' "Move to…" wires `open_folder_picker` (shell-owner).

### Deferred

The terminal's agent strip is a separate one-line strip on the tab chrome with
its own copy, and was **not** merged into `AgentStrip`. "The same conventions as
the terminal" may want that later; it is a terminal-owner change to drawn code
and would widen this phase.

## Boards

In `crates/mocks/src/q23.rs`. Boards 1–4 cover the lower pane only, which is
the part that changes; the grid area is an openly meta placeholder, never a
convincing fake.

| id | shows |
|---|---|
| `q23-results-closed` | the new default: bar, grid area, bottom line, Activity toggle at its right. No Messages |
| `q23-activity-open` | the docked panel, this tab's runs, the server's words under each run row |
| `q23-run-failed` | where an error lives now that Messages is gone |
| `q23-agent-in-file` | an agent's steps in this tab's panel, and the release row that defect 3 is missing |
| `q23-move-to` | the new "Move to…" and its folder picker |

## Decisions for the user, carried on the boards

Stated in each board's note so they are approved or overturned from the render,
not settled quietly:

1. **A failed run keeps the last good rows**; the grid does not clear. Clearing
   throws away what the user was reading because of an error that already has
   its own place, and neither the terminal nor the table tab erases earlier
   output on a failure. Rejected alternative: clear.
2. **Kept rows are labelled stale** — "Rows from 15:18 · this run failed" on the
   bar, and the same words on the panel's failure line so the two surfaces
   agree. Keeping context is only safe if nothing lets old data pass for new.

## Not drawn

The gutter ✗ beside a failing statement: boards 1–4 have no editor area.
