# Phase 21: one tab bar and the connection header

Phase 21 builds what the user approved on the canvas "Jnana phase 21: tabs" (slug `d1c7949c-34e7-4486-bfbc-571728147df6`, https://claude.ai/artifact/SuTg3nPpNNbQa8VzkCqYUm) on 14 Dec 2026, with app icon direction A. The canvas is the master blueprint for tabs: every later change to the tab bar, the connection header, the rail or the app icon is drawn there first. Branch `phase20/followup` (cut from main `d81e7f7`), shared with the phase 20 follow-up at the user's request.

## Why
Two tab bars (connections above, queries below) were too much to manage every day, and the tab and app icons were faint (11.25 px icons with 0.94 px strokes, 12 px titles, an app icon whose pale tile is 1.1:1 on a light Dock). Connections are a context, not a tab: one is current, and the bar shows what you do on it.

## Decisions (user, canvas approved)
| # | Decision | Boards |
|---|---|---|
| 1 | **One tab bar.** The connection tab bar and the whole concept of connection tabs go. The single bar holds query tabs, and only the current connection's. | PR, IN |
| 2 | **Every tab belongs to one connection.** Each connection keeps its own set of tabs. Switching connection swaps the whole bar to that connection's tabs and brings back its last front tab. No animation: bar, header and panel change in one frame. Only one connection is current at a time; nothing is cancelled by switching (running queries, open transactions and pending cards stay as they were). | BH, PN2 |
| 3 | **The scratch tab.** Every connection always has its scratch tab, pinned first, with no close button. ⌘W on it closes nothing and the status bar says "The scratch tab stays open." The fewest tabs a connection shows is scratch plus "+". | PR, KD, BH |
| 4 | **"+" opens a new tab.** A plain click opens a Query tab (⌘T). Its ▾ offers Terminal (⌃\`), Query (⌘T) and Table or view… (⌘⌥T: a picker of tables and views, then a grid tab). | KD |
| 5 | **The connection header**, persistent at the top of the left panel above every panel's content. Line 1: engine mark, connection name, environment word (Production in red), ▾ menu (Switch connection…, Edit connection, New terminal here, Disconnect). Line 2: live status (connected, reconnecting, error), the open transaction or Waiting, the agent holding the connection with Release…, or "1 other needs you". Release hides whenever line 2 also carries others. | PR, ST, PN |
| 6 | **Other connections keep working in the background.** Anything there that needs the user (an agent waiting, an open transaction counting down, a failed run) shows without switching: header line 2 ("1 other needs you"), that connection's row in the switcher (Waiting bars, ○, spinner) and the status bar. A click switches there. | ST, PN6 |
| 7 | **The switcher**: connected connections first, each with its tab count, live marks and ⌃⌘1–9; then recent; then all. | BH |
| 8 | **Production**: red lines only, never a red bar background. A 2 px red top edge across the bar, a full-red hairline under it, the red front line on the active tab, and "Production" in red on the header. | PR, ST |
| 9 | **Readable tabs**: kind icons 16 px with 1.33 px strokes, titles 13 px, contrast at least 3:1 in both themes for front and back tabs. Bar height 38 px (one bar saves 28 px). | PL, PR |
| 10 | **Kind hues** (icon colour, second cue after the glyph): Terminal violet (dark `#C39BF0`, light `#7444A6`), Query and SQL file magenta (`#E89AD8` / `#962C84`), Table or view olive (`#C3D17A` / `#5C6B10`). Scratch and Result history stay ink. Back tabs move the hue 18 % toward the bar colour. State marks (spinner, Waiting bars, ○, ✕, unsaved dot) sit in their own slot by the title and stay the only moving or changing part. | KD |
| 11 | **Bare icons everywhere.** No box, ring or tinted fill behind any icon; the agent is told apart by its bot glyph, lapis and name. Kept as containers: the app icon tile, AllowChip (without agent fill), callout panels. (Agent and You marks done in the phase 20 follow-up.) | GL |
| 12 | **The rail**: 18 px icons in 36 px buttons on a 44 px rail. Title-bar and bar icons 16 px. All rail icons on one vertical centre line (x = 22). | IC |
| 13 | **About Jnana moves** from the title bar's top left to the rail's foot, 12 px above the status bar: the bare brand glyph at 24 px in a 36 px button, the blue strip always full lapis, the rest muted at rest and ink on hover, 2 px focus ring. Same action, label and tooltip as today. The freed top left gets nothing new. | IC, IC5, EP |
| 14 | **App icon direction A**, the ink tile, keeping the blue strip. B and C were not taken. | AI |
| 15 | **⌘B with the panel hidden**: the rail keeps the current connection's engine mark at its top (status dot overlapping, not shifting it); clicking it opens the header as a popover. | BH5, PN10 |
| 16 | **Narrow sidebar** (below 220 px; minimum 188 px): Production shortens to Prod (Staging to Stg) and never hides; line 2 reads "Txn open 2:14", "Waiting" or "1 other"; Agent panel filters fold to All, Needs you and ▾; steps keep icons and drop state words. Only long names ellipsize, never marks or times. | PN7, PN8 |
| 17 | **Full screen**: the title bar's 80 px traffic-light inset becomes 8 px, so the sidebar toggle centres on the rail axis and Back, Forward and the tabs follow (72 px left). Only the inset changes, in the frame macOS's animation ends; nothing below the bar moves. The macOS menu bar slides over the bar on hover without reflowing it. | PN9–PN12 |
| 18 | **Connections panel**: the header is the only place naming the current connection; the list marks it in place (selected fill, bold, ✓) with live marks per row and the shortcut on hover. Tab counts live in the switcher. | PN1 |
| 19 | **Closing**: Disconnect asks about tabs with open transactions or unsaved files, then closes that connection's tabs. Closing a tab with an open transaction asks. A connection with no tabs but scratch stays connected and idle. | BH |
| 20 | **Agents**: an agent's terminal lands in its connection's bar with the bare bot; Show in Terminal and the status bar pill switch to the right connection first, then bring the tab forward. | BH, PN5 |

## Shortcuts (EP clash check)
| Keys | Action |
|---|---|
| ⌘[ ⌘] | Back and Forward (macOS convention); ⌃- and ⌃⇧- stay as aliases |
| ⌃⌘[ ⌃⌘] | Previous and next connection |
| ⌃⌘1–9 | Switch to connection N (⌃1–9 rejected: Run statement N on Linux and Windows) |
| ⌘⇧[ ⌘⇧] | Previous and next tab |
| ⌘T | New Query tab |
| ⌃\` | New Terminal tab |
| ⌘⌥T | Table or view… |
| ⌘⇧T | Reopen closed tab |
| ⌘W | Close tab (not scratch) |
| ⌘N, ⌘K, ⌘B, ⌘⇧O | Unchanged |

Old bindings: `crates/ui/src/actions.rs:221–222` (⌘[ ⌘] previous/next connection tab) and `:233` (Back/Forward).

## Build contract
- Draw from the canvas, not memory: the board sources are in the design agent's project (`lib/tabs.js` for every board, `lib/icons.js` for the Lucide and brand paths) and the published canvas. When a board and this table disagree, the board wins; tell the orchestrator.
- Every place a connection tab or its actions opened from is listed on the EP board with where it moves (Close connection → header ▾ Disconnect; Connections "+" → switcher; the Uncommitted chip → header line 2). None may be lost.
- Restore after restart brings back each connection's tabs and its front tab, and the current connection.
- First run with no connection: header and bar as drawn on BH.
- Tests: headless UI tests for switching (bar swap, front tab restored, nothing cancelled), the scratch tab (no close, ⌘W message), the "+" menu, "1 other needs you", the narrow rules and the shortcuts; shots for each PN frame in both themes.
- Docs: update `docs/HLD.html` (connection model, workspace layout) as a new decision, `docs/DESIGN.md` where it names the two bars, and the shortcut list in `CLAUDE.md` if it changes.

## 21b: panel headers (approved 14 Dec 2026)

The user approved the canvas "Jnana phase 21b: panel headers" on 14 Dec (source in `docs/prototype/phase21b-panel-headers/`, committed 54d3a71: boards PL plan, DB, SC, AG and CN with the chosen headers, MV what moves where and space saved, EP entry points; the rules are in `p21b.js`; the canvas has since dropped its "before" frames and the Inventory board). The user's ask: the current connection's details repeated at the top of the Database and Scripts panels, and the Agent panel repeated the agent, its state and Release. The canvas is the master for panel tops; when a board and this section disagree, the board wins; tell the orchestrator. Status: **built** (14 Dec; shell check green at 13:51Z; QA and the full test run still to come). The parts below say what the code does.

### The rule
**The connection header (decision 5) is the only place that names the current connection and its state.** A panel's top carries only what is the panel's own: its name, its filter, its actions, its counts, and for the Agent panel the agent it is about. Nothing a panel drops is lost: every action it had stays in the panel or is one click away in the header (EP board).

### Decisions (user, 14 Dec)
| # | Decision |
|---|---|
| 1 | **PanelBar**, a new design-system component (`crates/ui/src/system/panel_bar.rs`; it replaced two hand-made rows in each of Connections `connections.rs`, Database and Scripts `render_header` and `render_filter`). `PanelBar::new(id, name, &filter)` takes a `PanelFilter` entity, which wraps the panel's own `InputState` and holds whether the field shows; the panel's root takes `FocusPanelFilter` to open it. One 32 px row (33 px with its hairline) at the top of Connections, Database and Scripts, on the chrome surface (`title_bar`), with the panel's name at the start and kit ghost small icon buttons at the end, Filter first. Props: name, placeholder, actions, open (with its text). Name 14 px 600 foreground (it was 14 px 500 on the panel surface), no icon before it; the header stays 13 px 600, rows 13 px, meta 12 px. The panel is named in words, not only by the rail's selected icon; the connection is not. |
| 2 | **The filter is behind a button, at every width.** The field is not always shown. Filter (or ⌘F) opens a kit Input (small, cleanable, Filter prefix) over the name and focuses it; Esc or clearing it folds it back. While it holds text it stays open, so a filtered list always shows its filter. The Database filter keeps its "Filter, or ? to search" wording ("?" opens the palette). |
| 3 | **⌘F is scoped** (`FocusPanelFilter`, bound in `crates/ui/src/actions.rs` with `secondary-f`). With focus anywhere in the Connections, Database, Scripts or Agent panel, ⌘F opens that panel's filter and focuses it; with the field already open, ⌘F selects its text (an app binding on the field, ahead of the kit Input's own Search). Everywhere else ⌘F keeps its meaning: Find in results while a result grid has focus (`FindInResults`, context `QueryResults`), the kit Input's Search where a kit Input has focus (the SQL editor), and the terminal binds none. Contexts: `ConnectionsPage`, `ExplorerTree`, `ScriptsTree` and `AgentPanel` (`AGENT_PANEL_CONTEXT`, new: the Agent panel used to take its keys with `on_key_down`); in the open field a binding on `PanelFilter > Input` (`PANEL_FILTER_CONTEXT`) selects its text. No clash: none of those contexts bound ⌘F. F5 and ⌘R still refresh whichever panel is open. |
| 4 | **The blue line, one rule.** It is the kit Input's focus ring (the `primary` border) and shows only on a filter field with keyboard focus: just opened by Filter or ⌘F, or being typed in. A field that still holds text after focus moves to the list has the plain border; a closed filter (the name and the Filter button) never has one; the header row never carries a blue line. Lapis elsewhere is not a line: the agent's bot mark, a selected row's tint, "this tab". |
| 5 | **Database and Scripts lose their title rows** ("Database" with the seal, the connection and its state; "Scripts" with the connection): PanelBar's name replaces them. Refresh moves to the row's last button (F5, ⌘R and the palette's "Refresh sidebar view" as before). Scripts' Add folder… and Refresh go to the row; its folder row is named by its folder ("q2docs", the parent path as meta). The body's "Not connected" and "Can't connect" lines go to the header's line 2 (Connect, Retry); the body keeps the cause, Try again, Enter password… and Edit connection…, and says "Tables show here once connected." (`NOT_CONNECTED`); the explorer's connecting state shows the same note. |
| 6 | **Connections**: the row reads "Connections" with Filter, New connection (⌘N), New group and Look for databases. The count moves to the list's "All connections 4". |
| 7 | **Agent panel title**: the title section is the panel's top (no PanelBar row): the agent (bot mark, name, state) with its ⋯. The hold has no row of its own (the panel's Holds row and the Agent panel's use of `HoldLine` are gone): "since 16:02 · 1 terminal" is muted text on the title's next line, and an open transaction adds one ochre line ("Holds a transaction open: UPDATE, 14 rows"). **Release… is the first item of the title's ⋯**, opening the same confirmation, a `ConfirmPopover::anchored` shown where it is placed; ⋯ keeps Close finished agent terminals. |
| 8 | **Connection header line 2, a rule** (`header_ui.rs`): while the Agent panel is open, line 2 leaves the agent (bot, name, Release…) to the panel right below it. With the Agent panel closed, line 2 shows the agent and Release… as today. "Waiting for you" stays in line 2 and selects the waiting step. |
| 9 | **Agent removed rows and tabs.** The filter tabs All · Needs you · Changes · Problems go, with their counts and ←/→ on the list (`agent_log.rs` `Filter`, `render_agent_filters`; ←/→ become free). The run line "Waiting for your OK · c5" goes, whole row, and so does Stop code run on the panel (still one click on the run's own tab: the terminal strip, 17c, and the query tab strip, 17l; one statement: the step row's hover Stop on the Agent page). A Filter button sits at the end of the hold line; Filter or ⌘F opens a text filter on that line, which matches a step's text, its state words, its reason and its SQL, with the match count at the line's end while open. What is lost: one-click kinds and their counts. Still reachable: a waiting step from line 2 and the run's tab, changes and problems as rows with their own marks or by typing "failed", "refused", "UPDATE"…, every statement in Activity (⌘J). The words of the running line ("Running code · c85 · step 11") are left to settle with the build. |
| 10 | **Tables and views are leaf rows in the tree** (`crates/explorer`, explorer-owner; not only the headers): no caret, the caret's column left empty, no ←/→ expand on them; schemas and groups (Favorites, Often used, kind groups) still expand. Columns, indexes, constraints and DDL live in **Table details** (the row's menu, ⌘I, the bar's Table details button), the place for columns; a column's Copy name is its button or right-click menu there (Copy name, Copy all names; `inspector.rs`). Rows still open as before: double-click or Enter opens the table tab; the menu has Preview rows, Table details, New query on …, Copy name, Copy qualified name. Favorites children are leaf rows too. Only the columns of several tables side by side in the tree go. |

### Height saved (measured on QA's 2× shots and the code, `BAR_HEIGHT` 32 px)
| Panel | Before | After | Saved |
|---|---|---|---|
| Database, Scripts, Connections | title 32 + filter 32 + hairlines = 66 px | PanelBar row 33 px, open or not | 33 px |
| Agent, active | title 31 + hold 54 + filter tabs 33 = 118 px | title 34 + hold line 20 (with Filter) = 54 px | 64 px |
| Agent, waiting | title 31 + hold 48 + run line 33 + tabs 33 = 145 px | 54 px | 91 px |
| Agent, transaction open | title 31 + hold ≈ 70 + tabs 33 = 134 px | title 34 + hold line 18 + ochre 20 = 72 px | 62 px |
| Connection header | 56 px | 56 px | 0 |

The H1 header (chrome surface, 14 px 600 name, hairline) costs no height. The Agent tabs' row alone was 33 px (57 px where the four wrapped); it is included in the Agent rows above.

### Entry points
No shortcut is lost. New: the Filter button in each PanelBar row and at the end of the agent's hold line; ⌘F in a left panel. Moved: Refresh, Group and sort stays, Add folder…, New connection and the rest to the PanelBar row's buttons; Release… to the title's ⋯; Connect to line 2. Removed from the panel (still reachable as listed in decisions 5 and 9): the Agent filter tabs, the run line and its Stop, the tree's column rows and carets. The full list is board EP.

### Build contract
- Draw from the canvas. PanelBar and the Agent title go through the design system (D25 in the HLD): no one-off rows.
- Owners: `crates/ui` (PanelBar, `ConfirmPopover::anchored`; the Holds row folded into the Agent title), `crates/app` (header line 2 rule, ⌘F contexts and the Agent panel's key context), `crates/explorer` (leaf rows, Table details' Copy name), `crates/scripts` (its row).
- Tests: headless UI tests for the PanelBar (open on Filter and on ⌘F, stays open with text, Esc folds it), the ⌘F scope (a panel with focus, a grid, the SQL editor), the line 2 rule with the Agent panel open and closed, Release… in ⋯, leaf rows, and the Agent filter; shots for the DB, SC, AG and CN frames in both themes.
- Docs: `docs/DESIGN.md` (PanelBar, the blue-line rule), `docs/HLD.html` (D25 and D30, the Explorer row), `CLAUDE.md`'s shortcut line.

## 16 Dec: tab order, no access levels, one write card

Built on `tabs/regular-order` in two passes. First (commits 1da844c, 2c6e31e, 7f57d5f, 9f21d39, 8385cf2; canvas boards TB, AC, WC, AL, LK and AF, in the order the commit lists them, in `docs/prototype/phase21b-panel-headers/`). Second (commits 14cf242 to 0ce7535; boards AC, AN and WC approved: no agent mode, crisp prompts, Allow ▾, Autocommit on cards), which replaces parts of the first: rows 2 and 3 below say what changed. The user's calls of 16 Dec. Agent behaviour is in `docs/AGENTS.md` ("No access levels, one write card (16 Dec)") and HLD D16, D17, D25, D28 and D30.

| # | Change |
|---|---|
| 1 | **Tabs in opening order** (board TB; `workspace/bar_order.rs`). After the pinned scratch tab, query, file, table, terminal and Result history tabs share one list per connection in the order they opened; a new tab goes after the last, whatever its kind. Terminals and history no longer stick to the right end. Only the scratch tab is pinned and never closes. The bar, its clicks, ⌘⇧[ ⌘⇧], the tab list, Close tabs to the right and `session.txt` read this order. |
| 2 | **No access levels** (board AC). Access by environment and a connection's Agent access (Edit connection) are gone. On every connection, Production included, an agent's reads run at once and each write asks on the card. Only a connection's Read-only switch limits agents, and you. Old preferences load and drop their access settings. (First pass: agents ran only in their own terminals, elsewhere `ask_to_run`, and Agent mode's turn-on dialog stayed. Replaced by row 8.) |
| 3 | **One write card** (board WC). Every write (INSERT, UPDATE, DELETE, MERGE, TRUNCATE, DDL, and code blocks DO, PL/SQL and CALL) gets one ochre Write card, on Production too, with no typed name. One grant, "Always allow writes". Old per-kind and commits grants are dropped on update, never widened. (First pass: Deny · Always allow · Allow, and your own Always allow never applied on Production. Replaced by rows 8 and 9: the card is Deny (Esc), Allow (↵) and Always allow writes (⌘↵) in Allow's menu, the grant is Jnana-wide, and you have no Always allow of your own.) |
| 4 | **Commits never ask.** An agent's COMMIT and ROLLBACK need no card: the write you allowed carries permission to commit it, a DDL's implicit commit included. A COMMIT waits only when the transaction also holds your writes. |
| 5 | **Autocommit's end line** (board AL). With the terminal's Autocommit ticked, a successful write ends with a faded `-- committed by Autocommit · time` and no COMMIT is sent. Reads get none. |
| 6 | **Waiting on your lock** (board LK). An agent statement blocked by a row lock held by your own open transaction shows as waiting for your Commit: header line 2, the status bar, the Commit bar naming the agent, and "Waiting for you" in the block's margin. Detection per engine: PostgreSQL `pg_blocking_pids`, MySQL and MariaDB lock waits (needs the PROCESS privilege; `dev/seed_mysql_process.sql` grants it for the dev database), Oracle `blocking_session`. A blocker outside Jnana stays "Still running". |
| 7 | **Also fixed** (board AF). An agent's typing time grows with size: 0.5 s for one word, 1 s for one line, 0.25 s more per line, 2 s at most. Preferences takes the keyboard on a section click. A registered agent name survives resume and restore. The status bar names the front connection's wait first. |

Second pass (commits 14cf242 to 0ce7535; boards AC, AN and WC approved by the user):

| # | Change |
|---|---|
| 8 | **No Agent mode** (board AN; commit 6273077). `agent_mode.rs` and `turn_on.rs` are gone with their gates, the Activity line, the Preferences column and the macOS ask. A client asks once, on its first connect, in a crisp dialog (Esc no, ↵ yes). After that every connect shows "{agent} connected": a toast while Jnana is in front, a macOS notification while it is behind. An agent works in any tab: `run`, `list_tabs` and approval work in your terminals (as a guest, its name on its card and blocks) and in query tabs (an agent's write there has no tab gate). `ask_user` is removed for good; `ask_to_run` is only for when the agent wants you to run something: one Run in the same box under your prompt, `-- written by {agent} · run by you`, no agent permission applies, and an unanswered one ends `not_run` with `no_answer`. |
| 9 | **Permissions are Jnana's** (commits 14cf242, d85a670, 11700bc). One "Always allow writes" switch per agent covers every connection, Production included. Read-only is the only per-connection limit. Old per-connection and per-kind grants are dropped on load. Your own Always allow is gone (`Yours`, the My commits switch, `SetYourCommits`, `AlwaysAllowCommits`; old entries load and are dropped). Jnana's own questions never apply to an agent's statement (`CoveredQuestion` and the per-agent question switches are removed); your own stay as Run anyway. |
| 10 | **Crisp write card** (board WC; commit 424c423). "{agent} wants to write in {connection}", the reason, Deny (Esc), Allow (↵), Always allow writes (⌘↵) in Allow's menu. Its Autocommit tick starts at the agent's mode and decides that write (the choice is reported to the agent). The prompt is hidden while the card waits; once answered the card goes and the outcome stays in the block's state. |
| 11 | **Commits follow the Autocommit tick** (commit 14cf242, board AC). The Confirm commits setting left the connection dialog. `ConnectionProfile::autocommit_tick()`: ticked unless the old setting was on; none on Production, which always confirms. An old profile that had Confirm commits on opens with the tick unticked. The dialog's page is "Safety", with one group and no agent settings; Save keeps the tick, and the merge sheet no longer compares it. |
| 12 | **Preferences › Agents** (board AC; commit 231a466). Header: Let agents connect (a switch) and an ⓘ. One Agents table (agent, status, Always allow writes with Since, Remove; the "Add to Claude Code" foot). While agents work (Notify me, Bring Jnana to the front, Terminals per agent per connection). Code runs (the four limits with Reset, Saved code with Clear…). Built from the new `SettingRow`, `SettingGroup` and `InfoMark` (commit bc2ecdb, `crates/ui/src/system/setting_row.rs`); `NumberSetting` gained a Reset. |

**Open:** the workspace suite, the live databases (the lock-wait queries on all three engines) and the on-screen QA of these changes are still to run.
