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
