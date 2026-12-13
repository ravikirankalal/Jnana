# Phase 20: the Agent activity panel

Phase 20 rebuilds the Agent panel as the user approved it on the canvas "Jnana phase 20: agent activity" (slug `9ac311a1-5d5b-4cd2-ab03-ac90d952cbb9`). Branch `phase20/agent-activity`, cut from `0fbf7cf`. User-facing behaviour: docs/AGENTS.md ("Agent activity", "Wait notifications").

## Why
The panel had become a second terminal. Rows showed SQL, "Why:" lines, results, `{ }` answers, thread rails, a legend and a step rail. Selecting a row pulled its terminal forward, so reading the list kept moving the window. The terminal's margin already says who, when and the state in a few words and colours. The panel now says the same, stacked.

## Decisions (user, canvas approved)
| # | Decision |
|---|---|
| 1 | One row per step, at most two lines. Line 1: who (agent mark, You, or the step's number in a run), what in plain words, clock. Line 2: ◷ run time and the state word in the margin's icon and colour. Writes keep the 3 px side bar. Hairlines between top-level rows only. |
| 2 | No SQL anywhere in the panel. An unnamed statement shows Jnana's generated name, else its kind ("Begin transaction", "Update on orders"). File edits say "Changed N lines (A added, R removed)". |
| 3 | Code runs are a quiet head ("Run c85 · 2 steps" and state) with numbered steps under it. Flat: no boxes, rails, legend, "Agent activity" title or step rail. A run of more than 10 steps folds to its last 5, unless a folded step is selected or failed. |
| 4 | Only the selected row shows detail: the reason, the outcome in words, the user's part, what the agent was told, and one "Show in Terminal N" (↵, double-click). Waiting steps show "Answer in Terminal N"; Allow and Deny stay on the card. |
| 5 | Selecting a row moves nothing. Keys while the list has focus: ↑↓ select, ↵ show in terminal, Esc clear, ←/→ filters. |
| 6 | The header is like the terminal strip: mark, name, status (Working, Active, Waiting for you, Idle, Left · frees at, Released at). Below it: the hold line "Holds X" over "since 18:18 · 1 terminal" with Release…, the live run line with Stop code run, and what is always allowed. Close finished agent terminals is in ⋯. |
| 7 | Filters All, Needs you, Changes and Problems as segmented words. The front one sits on the selection fill, never blue. Needs you's count is ochre. Each filter has its own empty state (ST14). |
| 8 | Arrival flash (EP6–EP8). The block lights in the agent tint with a 1 px agent outline. It holds 200 ms, fades over 800 ms, then keeps the selection fill until the user clicks or types. Under Reduce motion: steady fill and outline at once, same end rule. |
| 9 | Entry points (EP1, EP4). ⌘⇧A shows agent activity (free in every context; ⌘J stays Activity). The palette entry shows the shortcut. The status bar's agent pill opens the panel with the waiting step selected, its terminal shown and the block flashed. A step chip or block label selects its step. The header's run line selects the waiting or newest step. |
| 10 | macOS notifications (EP5), only while Jnana is in the background, one per waiting step. Three cases: a write to approve, a Commit it waits on, the agent-mode dialog. Withdrawn when answered, cancelled or the agent leaves. No sound. Preferences › Agents › "Notify me when an agent waits for me", on by default. |

## Build contract
- **Model** (`crates/app/src/agent_log.rs`, pure). `Facts` → `Row` via `row()`: what, state, bar, ◷, also, kind and detail. Also `kind_words`, `told_words`, `edit_words`, `waiting_row`, `Filter` (keeps, counts, `empty_words`, `step`), `layout()` (breaks, run heads, folds) and `step_selection`. A block's state comes from `TerminalTab::block_facts` (`BlockFacts`, `MarginStatus`), the same source the margin draws from.
- **Panel** (`crates/app/src/workspace/agent_ui.rs`). `render_agent_page`, rows and detail, filters, keys on a focused list (`agent_list_focus`).
  - `select_agent_entry` only selects.
  - `show_agent_entry_in_place` brings the terminal (or file) forward and calls `arrive_at_block`.
  - Entry points: `open_agent_activity` (⌘⇧A), `open_agent_from_pill` and `open_agent_waiting`.
- **Header** (`crates/app/src/workspace/agent_status_ui.rs`). `render_agent_header`, `status_word` and `run_wait_words`. Release… is `ConfirmPopover::with_button`.
- **Arrival** (`crates/terminal/src/tab/collab.rs`). `arrive_at_block`, `arrival_look`, `end_arrival`, `FLASH_HOLD`, `FLASH_FADE`. Drawn as an overlay in `view.rs`, ended by a mouse-down in the tab or by typing at the prompt.
- **Notifications** (`crates/app/src/agents/wait_notify.rs`, pure). `Notices::step` decides what to post and what to withdraw. The workspace collects waits every second (`agent_waits`) and posts them with GPUI's `show_system_notification` (UNUserNotificationCenter on macOS). A click goes through `on_system_notification_response` → `answer_wait_notice`. The preference is `AgentPrefs::notify_waits`, default true.
- **Shortcut**: `jnana_ui::actions::SHOW_AGENT_ACTIVITY_KEYS = "secondary-shift-a"`.

## Notes
- A wait the user saw while Jnana was in front is never posted later.
- The allow-client dialog also posts ("… asks to connect to Jnana"). The canvas draws only the agent-mode dialog; its copy follows that one.
