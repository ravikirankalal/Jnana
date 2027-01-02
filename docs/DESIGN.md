# Jnana — design plan

Jnana (ज्ञान, "knowledge") is a desktop SQL client for PostgreSQL, MySQL and
Oracle. This plan follows GPUI Kit's normative Design Guides
(`.claude/skills/gpui-kit-design-guides`); where this file and the guides
disagree, the guides win.

## The task

| Question | Answer |
|---|---|
| Primary task | Write SQL against a live connection and read what came back |
| Objects | Connections → schemas → tables/views → columns; query tabs; result sets; activity |
| Always-available actions | Run (statement at cursor / selection / script), Cancel, switch connection, new tab |
| Information needed to decide | Which server and session you are on, transaction state, what exactly ran, how long it took, how many rows, whether rows were cut off |
| States | No connections (first run) · connecting · connected · connection failed · running · cancelled · error · empty result · truncated result · offline (server closed the session) |
| Keyboard path | `Ctrl/⌘+Enter` run at cursor · `Ctrl/⌘+Shift+Enter` run script · `Esc` while running cancels · `Ctrl/⌘+T` new query tab · `Ctrl/⌘+W` close query tab · `Ctrl/⌘+N` new connection · `Ctrl/⌘+K` command palette (find a table, file, tab or action) · `⌘Y` (`Ctrl+H` on Windows and Linux) Recent queries, the palette's `!` scope · `` Ctrl+` `` new terminal · `Ctrl/⌘+B` toggle sidebar · `Ctrl/⌘+J` toggle Activity |

## Transparency is the product

Legacy clients hide what they do. Jnana shows it, quietly:

1. **Activity log**: every statement sent to a server, by you *or by Jnana*
   (schema browsing, session probes, cancel requests), with origin, duration,
   row count or error. Nothing runs off the record.
2. **Result header**: the exact statement that produced the grid, the server
   time, the row count, and an explicit note when the row limit stopped the
   fetch ("Stopped at 10,000 rows — server told to cancel the rest").
3. **Column headers carry the server's type name** (`int8`, `VARCHAR2`,
   `DECIMAL(12,2)`), so you never guess how a value was typed.
4. **NULL is visibly different from an empty string.**
5. **Estimates are labelled as estimates** (`≈ 50k rows` from planner stats).
6. **Status bar names the session**: the connection's name at the front at all
   times (after the state's mark; in the bar's strong text; cut past 16 rem,
   whole in the tooltip; Production and Staging said beside it), then server
   version, database, user, backend pid / SID, and transaction state. Short of
   room the version gives way first, then the engine's name, then whole
   segments from the end; the connection's name never does (board
   `status-name`).
7. **Errors are shown verbatim** with SQLSTATE / ORA code, detail and hint.

## Tokens

Ink, paper and greys, with one accent: emerald `#009E4F`. The other hues are
manuscript pigments, and each has a job.

| Token | Light | Dark | Role |
|---|---|---|---|
| Paper (background) | `#EDEDE8` | `#191917` | main surface: editor and results |
| Chrome | `#DFDFD9` | `#1E1E1C` | rail, sidebar, tab, title and status bars |
| Ink (foreground) | `#1E222B` | `#E4E2DC` | body text |
| Accent fill (`primary`) | `#009E4F` | `#009E4F` | default commit, fills and washes; ink on it `#0B0B0C` |
| Accent line (`ring`) | `#008342` | `#009E4F` | focus ring, borders, underlines, thin marks |
| Accent text (`link`) | `#006B35` | `#00B85C` | links, accent words and icons |
| News (`info`) | `#4B515C` | `#A0A09E` | what happened, with no action (muted ink) |
| Success | `#1B655D` | `#6AC8BB` | success |
| Ochre | `#794C0B` | `#E0AE5C` | warning · open transaction |
| Madder | `#9E2F29` | `#F07C72` | danger · errors |
| Lamp-black wash (muted) | `#D8D8D1` | `#2A2A28` | secondary surfaces |

The dark theme's surfaces, rules and quiet text are neutral greys with the
faint warmth of the light theme's paper (red never under blue; a test holds
it), not a blue-black.

The accent comes as three tokens because one value cannot do all three jobs.
`primary` is a fill only (hover `#00A854`, pressed `#00913F`), with
`primary_foreground` on it: 5.6:1 (6.3 hovered, 4.8 pressed; white would be
3.5). As a line it is 2.98:1 on the light background, so lines and marks take
`ring`: 3.4:1 or more on every light surface, 4.1 on every dark one. Text and
icons take `link`: 4.6:1 or more on every light surface, 5.5 on every dark
one. Washes are `primary` at an opacity. News is not an action, so `info` is
not the accent. Success is turned a step toward blue to stand apart from the
accent's text, and is never told by colour alone. The tab colours a user
picks (`base.blue`, `base.green`) are colour names, not the accent.

The light theme is the dimmed paper (phase 28, board `light-theme`): the work
is the lightest thing on screen and the chrome sits a step behind it. It is
darker than the brand's paper (`brand/BRAND.md`), which is for print and the
site. Text, states, syntax and the fixed accents read at 4.5:1 or more on every
light surface. The values are
`crates/ui/src/themes/jnana.json` and `crates/ui/src/accents.rs`.

In syntax highlighting keywords and booleans are the accent, in its text
shade, semibold (`#006B35` light, `#00B85C` dark), and data types the same at
normal weight. The rest is not the accent: strings, numbers and constants sand (`#665640`,
`#D8C4A2`); table names lime-olive semibold (`#4B570D`, `#C3D17A`); functions
ink semibold, identifiers ink, operators and punctuation muted ink; comments
grey italic (`#585D66`, `#80807E`). Selected text takes a light accent wash
(`#009E4F26` light, `#009E4F3C` dark), light enough for a keyword on it to
keep 4.5:1 on the editor and on the cursor's line. The dark comment grey is the one syntax colour under
4.5:1 (4.45 on the editor, 3.27 selected). Engine identity uses a neutral badge;
status uses icon + text, never color alone.

**Type**: Inter for chrome and JetBrains Mono for SQL, result cells,
identifiers and timings, both embedded in the app (`crates/ui/assets/fonts`,
SIL Open Font License) and set in the theme, so every platform matches the
approved mockups. The theme's base size is 15px (`font.size`), so `text_sm`
is the mockups' 13px chrome text and `text_xs` their 11px meta text. Scale from the
kit (`text_xs`…`text_lg`); no ad-hoc sizes.

**Geometry**: theme radius tiers only, medium density for chrome, compact
(`small`) for the result grid, schema tree and activity table. Spacing from the
kit's rem scale. No raw `px()` except documented hairlines.

Documented terminal hairlines and sizes (phase 6, decision 16):
- the psql header rule, a 1px bottom border under a result's headings, as wide as the table (the rule row itself takes no height);
- the mysql `+---+` and SQL*Plus dash rows, drawn at half the line height;
- the gutter's transaction rail and status dot.

Documented tab-strip sizes (phase 6, decision 17; one bar since phase 21):
- **One bar** (phase 21, canvas "Jnana phase 21: tabs"): the title bar holds the current connection's tabs (query, table and terminal; the Result history tab was removed in phase 23). There is no connection strip and no second documents strip.
  - No tab is pinned and there is no scratch tab: every tab has its ×, moves and closes, and query, file, table and terminal tabs share one list in the order they opened, a new tab going after the last whatever its kind, so terminals no longer sit at the right end.
  - "+" opens a query tab; its ▾ offers Terminal (⌃\`), Query (⌘T) and Table or view… (⌘⌥T).
  - The left end: the window buttons, then the sidebar toggle and Back / Forward (About moved to the rail in phase 21).
  - The tab list (phase 21, board PL f2, f3; its place from board `tabs-from-panel`): after Forward and before the first tab, right-aligned at the left panel's line while the panel is open; none without a connection. Its tooltip and name say how many tabs there are ("Tab list · 9 tabs"). Its menu opens from its left edge: a search field "Find a tab on {connection}", every tab with its kind icon and live mark, the front one checked, then Recently closed, what ⌘⇧T reopens.
  - The tab in front has a ▾ menu of its own. Every kind has Close other tabs (disabled when it is the only one), Close tabs to the right (disabled on the last tab) and Close tab ⌘W; query and table tabs also Rename, Duplicate tab or Open as query, Move left and right and Copy SQL; terminal tabs also Rename…. Close other tabs (⌘K too) keeps the tab in front, whatever its kind, and closes every other kind; Close tabs to the right closes those after it. Where that would stop something (a running statement, an agent's waiting card), one question first, as Close connection's ("Close 3 tabs to the right?"); then what closing each alone would ask, one after another; Cancel stops there. A file changed on disk under unsaved edits is never closed or written over without asking ("changed on disk; your edits aren't saved"), closing several tabs names such files in the first question ("Edits not saved: c.sql changed on disk"); quitting and closing the connection keep the text, say nothing of it unless it can't be kept, and the tab comes back with it; and ⌘⇧T brings the edits back still asking Reload or Keep mine. Save all skips such a file and says which ("orders.sql changed on disk: not saved", leading to the tab); ⌘S (and Save from the menu or palette) asks once, "Replace the version on disk?" with Replace or Cancel, bringing the editor back if the output hid it, and asks again if the file changed once more meanwhile (every write of a tab's file reads it first: where it holds what Jnana neither read nor wrote, nothing is written and the bar comes, whether or not the watcher saw it; quitting and closing the tab or connection look first, so typed text is kept as a known change's is; a program that writes in the milliseconds between that read and the write is still written over. A file that isn't UTF-8 text is read and run but never written, by the user or an agent: its bar says so with Save as… (a UTF-8 copy), and typed text is kept as a changed file's is. A statement holding letters that couldn't be read is sent by nobody (run, explain, export, an agent's run): a file run stops before the first one and lists what didn't run. One file open in two tabs (two connections, or two spellings such as a link): what one writes is a change made elsewhere to the other, and neither writes over what it hasn't read. Text a file may not take is drafted while it is typed, so a crash keeps it. The status bar says "Saved" only where the file has the tab's text, and a "not saved" goes once Replace, Keep mine or Reload settles it. Each restored tab's cursor and scroll come back. A byte order mark is never part of the text or a statement; a save writes it back. A tab reopened with ⌘⇧T comes back at its place, and after Reload, Undo brings the replaced text back (a badly read one is asked about before it is written over a file that reads well). A file another program deleted or moved is said in the status bar, never "Saved", and its text counts as unsaved: ⌘S writes it back at its place, closing asks, quitting and closing the connection keep it as a draft, and nothing brings the file back by itself (an edit does, as before). Over saved text, whatever another program puts in the file is taken quietly, also an earlier text of the tab's (a checkout, a restore) or one back after the file was gone, and as one step: Undo gives the saved text back, and it is then the user's edit. The bar asks (Reload / Keep mine) only over text not yet saved. An agent's edit, like its save, is refused on a deleted file. A file deleted and made anew at once, as some programs save, is an ordinary change. The bar goes once the file holds the tab's text again; Reload takes what the file holds as it is pressed, and says so, keeping the tab's text, where the file is gone or can't be read. A badly read file's statements stay unsendable until Reload or Keep mine, also once another program made it UTF-8); the bar's own Keep mine and Reload are the answer and ask nothing; an agent's save_file, run_file, edit_file, rename_file, move_file and delete_file on it are refused with the reason (read_file gives the tab's text), and a delete card raised before the change says so with Delete off. A statement that starts while several tabs are being closed is asked about before any closes.
  - The right end is the window's own two: Table details and the Preferences gear (canvas 7.13). Split and Pop out are not built.
  - The switcher opens with a search field, "Switch connection…": typing keeps the matching connected rows and every matching saved connection (under Saved), the first match selected; ↑↓ move, ↵ switches, Esc closes.
  - **The first page** (board `start-view`): one column of 660px beside the Connections panel. "Connect to a database", the find field with New connection…, then every connection, no groups and no box. **The scan's log** (`StepLog`) stands in a 255px column at the list's right, kept whether open or folded, so the list never moves: the scan's line and progress (then when it looked), every place in its group with what came of it (waiting, reading…, its count, Not installed, Couldn't be read with the reason, Switched off, not read), Stop or Look again, Where Jnana looks… and, on the first start, the promise. It opens with a scan and stays open after it; on a later start it is folded; one click on the chevron opens or folds it, remembered while the window lives. A pane under about 990px has it across the foot instead, in three columns while scanning, then one line. Over open tabs it is folded unless a scan runs. Where Jnana looks… uses the same words for places and states. A row never opens or changes height; one row is lit and carries the only filled button and ⋯ (Edit…, Copy connection string, Duplicate…, Move to group…, where they apply Connect anyway and Enter password…, then Delete… apart; the same on right click). What is wrong stands in a row's second line with the one fix as its button. Database marks keep their brand colour in every state and stand beside both lines, 28 px, as in the connection header (`TWO_LINE_MARK`). Order: just found and used last first, then those that answer, trouble last; taken when the page is shown, once more when the states then arriving are in unless the user has touched it, else it stands. While it shows, the panel leaves out when Jnana last looked. **Saved connections that couldn't be read or saved** (board `unread-connections`, `docs/PHASE39.md`): a note between the title and the list, on the rows' mark line, stays as long as it is true; with nothing read there is no word of "no databases found" and no scan by itself; the panel's count says what is missing ("3 shown, 1 not read", "not read", "3, not saved"); with tabs open the status bar says it in a few words, a press showing this page. Jnana signs in by itself only to databases on this computer. **Over open tabs:** ↵ or a click on "New connection…" in the palette shows the same page in the documents' place, no tab lit; a row with a tab says what the window's connection is: connected, "open now" with Go to tab; otherwise why not (couldn't connect with the reason, asks for the password, connection lost), with the button that helps (Edit…, Check again, Enter password…, Reconnect) and Go to tab in ⋯. Enter on a typed address always means the address, and one that can't be read says why. Esc or ⌘W goes back to the tab, focus and panels as before; choosing or opening a tab or connection leaves it, as does an agent's step bringing its tab forward (never while the user types). Commands for a tab (run, save, format, find, close connection) do nothing there and the status bar says why. A connection's own row in the palette connects as before and outranks "New connection…" while its name is typed.
  - Restore after restart (phase 21): the connections open at quit come back with their tabs and front tab, and the one that was current reconnects. This replaces 11f's "Jnana never reconnects by itself" for the current connection only: a Production connection, or one whose password Jnana doesn't keep, shows its tabs and waits for the header's Connect (which asks for the password); the other connections stay held until switched to. With Preferences › General › Reopen a connection's tabs off, launch shows the start view as before.
  - Quitting (phase 30): ⌘Q asks only when something would be lost (a running statement or code, changes not committed, text that can't be saved, an open transaction with writes). On macOS a log out, restart, shut down, the Dock's Quit and another program's quit get the same question: the quit is cancelled, macOS says Jnana interrupted it, and the user chooses it again after answering. Nothing at risk, or asked a second time, Jnana quits at once.
  - The right end, before phase 21: Table details, then the Preferences gear (canvas 7.13). At least 96px of empty bar stays before them for dragging the window; the tabs shrink or scroll first.
  - Connections are switched in the connection header at the top of the left panel (its engine mark, 28 px, stands beside both lines: the user, 27 Dec 2026; its ▾ is the switcher: Connected with tab counts and live marks, Recent, All connections…, New connection…, then the current connection's New terminal here, Edit, Duplicate, Reconnect, End session, keep tabs, and last, apart, Close connection). A row whose connection an agent holds shows the bare violet sparkles. Every open connection ends in a ✕ ("Close {name}"): under Open in the Connections panel and on the switcher's connected rows. Close connection always remembers the tabs (only closing a tab forgets it); untitled text, unrun terminal prompts and pending file edits are written first, and a failed write stops the close. It asks only where something is lost or stops: "Close {name}?" with a line per stake, from what can't be got back to what merely stops (changes roll back, changes that haven't run are discarded, edits that can't reach their file are lost, a running query stops, an agent loses the connection), Show on a line with a tab, Cancel and Close connection. With nothing at stake it closes at once. The status bar then says "Closed {name}" with Reopen (also in ⌘K) until the user opens a connection or a tab, or runs. After the last one the start view shows with the Connections panel beside it. With no connection (first run) the bar holds only a + that opens the connection picker, and the header says "Pick a connection, or add one (⌘N). The + opens the same picker." A connection left with no tab stays connected. Line 2 says the one thing to know (waiting, an open transaction, the agent holding it with Release…, or the session's state with Try again or Connect), and "1 other needs you" switches to another connection that waits.
- **Narrow panel** (phase 21, decision 16): below 220px (the panel's minimum is 188px) the header shortens, never hides: Production reads Prod and Staging Stg; line 2 reads "Waiting", "Txn open 2:14" and "1 other" (their accessible names keep the full words). Only long names ellipsize, never marks or times.
- **Full screen** (decision 17): the bar's 80px window-button inset goes, and the sidebar toggle sits in a rail-wide box at the window edge, centred on the rail's axis; Back, Forward and the tabs follow. Only the inset changes; macOS's menu bar slides over the bar without reflowing it.
- **Shortcuts** (phase 21; `jnana_ui::actions`): ⌘[ / ⌘] Back and Forward (a table tab's trail first, then the tabs visited); ⌥↵ (Alt+Enter) follows a foreign key from the selected cell of a table tab, ⌥⇧↵ into a new tab; ⌃⌘[ / ⌃⌘] previous and next connection; ⌃⌘1–9 connection N in the switcher's order (the switcher shows each row's key); ⌘⇧[ / ⌘⇧] previous and next tab across the whole bar; ⌘⇧T reopens the query, file or table tab closed last on the connection, this session only (terminals aren't reopened: their blocks go when they close). Off macOS the connection keys are Ctrl+Alt+[ / ] and Ctrl+Alt+1–9 (Ctrl+1–9 is Run statement N there); checked free in Jnana, the kit's input and the terminal prompt.
- **The active tab's line** (`jnana_ui::ACTIVE_TAB_LINE`, 2px) lies on the bar's 1px bottom hairline under the front tab.
  - It takes the current connection's environment: `danger` on Production, `warning` on Staging, `ring` (the accent's line) otherwise, and `muted_foreground` in an inactive window.
  - Production also gives the bar a 2px `danger` top edge and a `danger` hairline under it; never a red background.
- **The tabs** sit 1px lower, on the title bar's hairline row, so the line meets that hairline flush.
- **The bar is 38px** (`jnana_ui::TITLE_BAR_HEIGHT`, phase 21 decision 9) and holds the kit's large tabs, **`jnana_ui::TAB_HEIGHT`** (36px, the kit's fixed large `TabVariant::Tab` height).
- **A tab** (board PR): 12px inset (`TAB_INSET`), the 16px kind icon (`TAB_ICON`; Lucide's stroke draws 1.33px at that size), 8px, the 13px title (`TAB_LABEL_SIZE`), the 16px state slot (`TAB_STATE_SLOT`), the close button. Behind the front tab they shrink to 120px, then the bar scrolls; the front tab keeps up to 260px.  - The kit's Tab forces text_sm, so titles are children (`jnana_ui::tab_label`, with the tab's `aria_label`).
- **Kind hues** (decision 10; `jnana_ui::TabKind::hue`, fixed accents `Accent::TabTerminal`, `TabQuery`, `TabTable`, `TabView`): the kind icon only, on tabs and on the left panels' lines (`ObjectMark`, phase 37). Terminal violet, Query and SQL file magenta, Table the brand's emerald (dark `#00B85C`, light `#006B35`: its text shade, as the shade for lines and icons falls under 3:1 behind the front tab; olive until Jan 2027), View and materialized view light cyan (dark `#78DDFB`, light `#014867`). A table's mark shares the brand's green with the accent, success and you on purpose: the glyph tells them apart, never the colour. Table names in SQL stay olive, since the keywords beside them are this emerald. A back tab's icon mixes 18 % toward `title_bar`.
- **Key colours**: a key has a key's colour, never its table's, in Table details, Edit schema and the schema map alike. `Accent::PrimaryKey` (olive, dark `#C3D17A`, light `#4B570D`): its glyph, "PK" on the map and the lines that arrive at it. `Accent::ForeignKey` (apricot, dark `#F0A37E`, light `#9A431B`): its glyph, "FK" and the lines that leave by one. On the map the accent is only what you point at or have chosen.
- **Identity colours** (phase 25, board `identity-colors`; fixed accents `Accent::You` and `Accent::Agent`, each used for nothing else): you are Emerald (dark `#5BD68B`, light `#166B38`), the agent is Violet (dark `#A58CFF`, light `#5B38C9`), at least 25° of hue apart. The agent's glyph is Lucide Sparkles (`AppIcon::Agent`). `Tone::Agent` derives from `Accent::Agent`, not from the theme's primary.
- **The state slot** holds the tab's one mark: the spinner while it runs, else the pin (transaction or held session), else the unsaved dot, else the unseen-results dot. The kind icon never changes. An agent's terminal adds the bare violet sparkles after its kind icon.
- **The rail** (decision 12): 44px (`RAIL_WIDTH`), 36px buttons (`RAIL_BUTTON`) holding 20px icons (`RAIL_ICON`; larger than the tab bar's, the user's word of 27 Dec 2026), all on the centre line. The views start at the top; About Jnana stands alone at the foot (the user, 27 Dec 2026: "we should move the app icon to left bottom corner, instead of top"; it headed the rail since phase 28, board `rail-mark`): the brand glyph at 28px (its selected column travels round the cube while any query is in flight, boards `running-mark`; still under reduced motion), every line 10.5 wide on a 208 cube (`MarkLines::Even`), its ink and `primary` each mixed a little toward the rail's colour (`MarkShade::Soft`; only the rail, the other marks and the brand files stay at full strength), on the rail's own padding. The rail is the same with the panel open or hidden (⌘B): nothing is added or moved (the user: the icons stay fixed). Agent is the fourth, after Scripts, always there (board AG, revised by the user for alpha.35): grey with no agent, blue while one is connected; with no agent its page says how to connect one, with no connection too, and a second click closes it like the others. The connection and its header are reached by opening the panel (a rail icon, ⌘B), and switched with ⌘K and ⌃⌘1–9.

## Icons

One family: Lucide, the set GPUI Kit's components already draw. Code names the
concept, not the glyph (`jnana_ui::AppIcon`), so a concept looks the same on
every surface and no glyph means two things. The table lists every `AppIcon`
(94 in `crates/ui/src/icons.rs`); a new concept gets a row here and a variant
there, together.

| Concept | Icon | Where |
|---|---|---|
| Jnana | the brand mark, a cube with a selected column, drawn by `jnana_ui::BrandMark` (see [Brand mark and loading animation](#brand-mark-and-loading-animation)) | title bar, splash, first run, no connection, About |
| Schema | `folder` / `folder-open` when expanded | tree |
| Table | `table` | tree, palette |
| View | `view` (an eye in an open frame) | tree, palette |
| Materialized view | own glyph: the eye in a table's closed frame | tree, palette |
| Primary key | `key-round` | tree column |
| Run statement | `play` | query-tab row, palette |
| Run file | `file-play` | query-tab row (beside Run, no words; Run on the accent, Run file on a file's magenta: the user, 27 Dec 2026), palette |
| Cancel · stopped at the row limit | `circle-stop` | running receipt, result receipt |
| Cancel what runs | `jnana-stop` (a filled square) | the query-tab row: Run's or Run file's place while it runs |
| Explain · plan | `list-tree` | query-tab row, palette |
| Export | `download` | result receipt |
| Recent queries (query history) | `rotate-ccw-clock` | palette (⌘K `!` scope), query tab, the terminal's ⌃R search |
| Search (everything) | `search` | palette, query tab, find, the terminal's settings sheet |
| Filter (this list) | `list-filter` | tree filter |
| Pin column · pinned column | `pin` | result column header (always on a pinned column, on hover otherwise) |
| Add to favorites · favorite | `star` / `star-fill` on a favorite | tree row (always on a favorite, on hover otherwise), Favorites folder, palette |
| New · add | `plus` | connection tabs (open a connection), query tabs, palette |
| Close | `x` | connection tab, query tab, palette |
| Preferences (the app's) | `settings` | query-tab row, palette |
| One surface's own settings | `settings-2` | the terminal's settings sheet, palette |
| Reset to defaults | `undo-2` | the terminal's settings sheet, palette |
| Terminal | `square-terminal` | a terminal's tab, palette |
| Query tab | `file-code` | query tab, palette |
| Switch to light theme | `sun` | palette action (shown in the dark theme) |
| Switch to dark theme | `moon` | palette action (shown in the light theme) |
| Success | `circle-check` | activity, connection test, statement outcome |
| Warning | `triangle-alert` | open transaction |
| Error | `circle-x` | activity, status bar, connection status, inline errors (the Messages and Result history tabs it once marked are gone, phase 23) |
| Info | `info` | activity notes, setting rows, a cancelled table load |
| Working | the kit's `Spinner` | connecting, running tab, test |
| Copy · just copied | `copy` · `check` | copy commands, inspector |
| Insert at the cursor | `corner-down-left` | inspector column rows |
| Raw text view | `braces` | query tab, palette |
| Reconnect | `refresh-cw` | a failed, dropped or closed connection |
| A connection waiting for a click | `jnana-power` | the Restore card |
| A code run (braces and play, in Code block cyan; not an actor) | `jnana-code-run` | the Agent panel's run heads only |
| What an Agent-panel entry is about | one glyph per `EntryKind` (24 kinds; `KindMark`) | the Agent panel's rows and its legend board; ink by what it did (a run that reads the primary green, other reads muted, write yellow, delete and denied red, allowed and connect green, terminal violet, not run muted), never by how it ended |
| Sidebar · Inspector · Output panel · Dock right | `panel-left` · `panel-right` · `panel-bottom` · `columns-2` | window toggles, palette |
| Activity | `activity` | palette |
| Maximize · restore | `maximize-2` · `minimize-2` | panes |
| Back · forward through tabs visited | `chevron-left` · `chevron-right` | title bar, palette |
| Format SQL · word wrap · find in the editor | `list-indent-increase` · `text-wrap` · `text-search` | editor toolbar, palette |
| More commands for a region | `ellipsis` | query tab, Scripts, terminal |
| Group and sort | `arrow-down-wide-narrow` | the sidebar's Group and sort menu |
| Database view · Scripts view · script file | `database` · `file-text` | sidebar rail, palette |
| Refresh · refreshing | `rotate-cw` · `loader-circle` | sidebar views, schemas, folders; the arc that spins |
| Compute a value (Aggregation's Σ) | `sigma` | a table tab's column menu (Count, Sum, Average) |
| Sort mark: not sorted · ascending · descending | `arrow-up-down` · `arrow-up` · `arrow-down` | a table tab's column headers (marks grid) |
| A column's filter mark | `funnel` | a table tab's column headers; the query bar's own Filter stays `list-filter` |
| Follow a foreign key | `arrow-right` | a table tab's key cells, on the pointer's cell and the selected one (board `foreign-keys`) |
| A table's schema tab (an experiment) | `layers` | the tab, in the table tab's hue (board `schema-map`) |
| Open as query | the Query kind icon (`file-code`, query hue) | a table tab's menu, the bar end's menu and the palette; no button |
| Needs a password | `lock` | the palette's "Enter password…" |
| Disclosure open · closed | `chevron-down` · `chevron-right` | the Disclosure component, menu parts, the terminal's menu button |
| Edit · rename | `pencil` | a table tab's edit mode, palette Rename…, an agent's edit step |

Rules:

* Icons supplement a label; only well-known symbols stand alone (add, close,
  preferences), and those carry a tooltip or an accessible name.
* Structural icons are muted ink at the kit's icon sizes (`xsmall` in dense
  status text, `small` in rows and buttons). Colour is spent on status, and
  status always has text beside it; and on what opens as a tab, whose line in
  the left panels carries its tab's icon, size and hue (phase 37,
  `ObjectMark`; schemas, folders and missing objects stay quiet).
* A row whose neighbours have icons keeps an empty slot, so names share a spine.
* Left as text on purpose: menus, output tabs, document tabs, column headers,
  the status bar's session segments, Preferences, and the engine (PG / MY / OR
  badge: vendor logos are trademarks, and an invented pictogram would have to
  be learned).
* A glyph Lucide lacks is drawn on its 24-unit grid with a 2-unit round
  stroke, no fill and `currentColor`, and named `jnana-*`.

## Brand mark and loading animation

The brand kit lives in `brand/` (guide: `brand/guide.html` and
`brand/BRAND.md`; every file is generated by `brand/source/build.py`).

**The mark** (approved 31 Dec 2026, canvas "Jnana icon, simplified"). An
isometric cube of three whole faces: one solid block of data. The left face is
split at its middle into two columns; the right column and the whole right face
are emerald: the column a query selected, and read as one shape, a J for
Jnana (the right face the stem, the selected column the hook). Fixed geometry:
exact 30° isometric, split at 0.5, seams 6/208 of the height as real gaps on
every face edge and the split. One drawing at every size; it is never redrawn,
thinned or re-proportioned for small sizes. On the app icon the hexagon is 600
tall on Apple's 824 tile body, centred, its corners on a 300 px circle. The icon
has two tiles, one per mode (1 Jan 2027): light `#F7F7F4` with the cube in
`#1E222B`, dark `#17191E` with the cube in `#E4E2DC`, the column `#009E4F` on
both. macOS 26 and later switches by itself; older macOS, Windows and Linux have
the light one. The mark's colours are the theme's
ink and `primary`: `#1E222B` / `#009E4F` light, `#E4E2DC` / `#009E4F` dark (a
logo, so not held to 3:1; on the light background it is 2.98:1).
Files: `brand/logo/jnana-mark.svg`, `-dark.svg`, `-mono.svg` (`currentColor`).

**The loading animation.** The selected column travels around the cube: the
cube's four sides are a band, and the lit part moves along it from the left
edge, across the front corner and out behind the right side, then comes back
round. The top never moves.

| Property | Value |
|---|---|
| Band | The cube's sides, full height, 4 face-widths around; the two front faces (0–2) are visible |
| Lit part | 1.5 face-widths long, the length the static mark shows |
| Motion | Constant speed, one turn per 2 s, linear, loops forever |
| Rest pose | Frame 0 is the static mark (lit tail at band position 0.5); the loop starts and stops there |
| Seams | Every ink/lit boundary keeps the mark's seam; a piece narrower than 1.2 seams is not drawn |
| Off screen | For about one eighth of a turn the lit part is behind the cube and no accent shows; that is intended |
| Reduced motion | Show the static mark, not the animation (the SVG does this itself) |

Where the mark is used (`jnana_ui::BrandMark`, theme ink and primary): the
foot of the rail, 28 px, opening About (phase 28; there, and only there, every line is 10.5 wide on a
208 cube, where the brand drawing's are 6, so they hold at 28 px); the first-run
screen, 56 px above the heading; "No connection open", 36 px above the
heading; Preferences › About, 48 px at the top. Not in empty query tabs,
results, menus, dialogs or the status bar.

**Splash.** When opening takes longer than 200 ms, the window shows the
loading mark, the name and the version until the workspace is ready, at least
600 ms, then fades out in 150 ms (`crates/app/src/startup.rs`). `JNANA_NO_SPLASH=1`
turns it off; the screenshot harness sets it so runs are deterministic.

Where the loading animation is used: app-level waits that have no other progress to show, such as
the startup splash and the first connection of a session, shown at 32 to 96
px, centred, with a plain text label under it ("Connecting to shop…"). Inline
and row-level waits (running tab, connection test, a running statement) keep
the kit's `Spinner`. Never show both at once.

Files in `brand/motion/`:

| File | Use |
|---|---|
| `jnana-loading.svg` | Web and docs: follows the viewer's light/dark theme, stops for reduced motion |
| `jnana-loading-light.svg`, `-dark.svg` | Fixed theme |
| `jnana-loading-light.png`, `-dark.png` | Animated PNG with transparency, 256 px, 60 frames |
| `jnana-loading-light.gif`, `-dark.gif` | Where only GIF works; 128 px on the theme background |
| `jnana-loading-poses-*.png` | Six key poses for reference |

To build it in the app (GPUI), draw the mark's faces as paths and animate only
the sides: for time `t`, the lit part's tail is at band position
`0.5 + 4 · (t mod 2 s) / 2 s`; clip the interval `[tail, tail + 1.5]`
(wrapping at 4) to the visible faces `[0, 1]` (front-left, `x = s`) and
`[1, 2]` (front-right, `y = 2 − s`), and inset every piece by half a seam.
`brand/source/motion.py` is the reference implementation.

![Loading animation key poses, light](../brand/motion/jnana-loading-poses-light.png)

## Layout

Sidebar workspace + document tabs (a "document workspace" shell).

```
┌ TitleBar: ● ● ● [● shop PG ×][⊗ legacy MY][● hr OR] +       (drag space) ┐
├ Sidebar ───────┬ Query 1 │ orders │ +           [Run ⌘↵] [Explain▾] [Cancel] ⚙ ┤
│ Filter tables  │ ┌ Editor (SQL, line numbers) ──────────────────────────┐ │
│ ▾ public       │ │ SELECT * FROM orders WHERE status = 'paid'           │ │
│   customers    │ └──────────────────────────────────────────────────────┘ │
│   orders       │ ═════════════ resize handle ═════════════════════════════│
│                │ Results │ Messages │ Activity       1,000 rows  12.4 ms   │
│                │ ┌ DataTable (virtualised, typed headers) ───────────────┐ │
│                │ │ id int8 │ status text │ total numeric │ placed_at ... │ │
│                │ └───────────────────────────────────────────────────────┘ │
├────────────────┴───────────────────────────────────────────────────────────┤
│ StatusBar: PostgreSQL 16.4 │ shop │ postgres │ pid 4123 │ Auto-commit      │
└────────────────────────────────────────────────────────────────────────────┘
```

* Title bar: only the open connections, one segmented tab each (status
  indicator, name, engine badge, close), then `+`. The rest of the bar is
  empty and drags the window. `+` lists the saved connections that are not
  open, then New connection…; picking one opens its tab with one empty query
  tab. A tab's context menu has Reconnect (when lost or failed), Edit
  connection… and Close connection. Closing a connection ends its session and
  its query tabs; it asks first only when one of them is running or the
  session has a transaction open. Tabs share the bar up to 15 rem each and
  truncate their names; below 8 rem the strip scrolls and gets an overflow
  menu; narrow tabs show the close button only on the tab in front. Failed and
  lost read from the indicator's shape, with the words in the tooltip and the
  sidebar and status bar. The brand mark stands at the rail's foot
  (it opens About); no search box: `⌘K` opens the palette, which also
  lists the saved connections.
* Each connection keeps its own query tabs and remembers which is in front;
  the query `+` and `Ctrl/⌘+T` add one to the connection in front, `Ctrl/⌘+W`
  closes the query tab in front. Opening SQL from the tree, the palette or
  history targets the connection it came from, opening its tab if needed.
* The sidebar is the schema tree of the connection in front; with none open
  it points at `+` and `⌘K`, and the main area offers Open connection ▾ and
  New connection…. Startup opens the first saved connection, as before; open
  tabs are not restored.
* Sidebar: min 200, default 260, max 420; collapsible (`Ctrl/⌘+B`).
* Editor / results split: vertical resizable, editor default 40%.
* Everything aligns to one leading spine per region; numbers right-aligned.
* Only the grid and tree scroll; the window never scrolls.
* Pinned result columns come first, in the order they were pinned, and stay at
  the grid's left edge (the table's fixed columns, with its edge line after
  them) while the rest scroll. Pin or unpin from the column header's pin
  button or menu, the cell menu, or `Ctrl/⌘+Shift+P` on the selected cell;
  unpinning puts a column back where the server sent it. Pins are remembered
  per connection and table for a plain one-table SELECT, else per set of
  column names, in `column-pins.json` in the settings directory. Copy and
  export keep the server's column order.
* Favorite tables: "Favorites" is the first folder of the schema tree, above
  the schemas, while the active connection has favorites; it opens when it
  first appears and otherwise collapses and filters like a schema folder. Its
  children are the favorites in the order they were added, each the same row
  as under its schema (schema after the name, muted, when the tree has several
  schemas) with the same actions, menu and keys. (Phase 21b: a favorite is a
  leaf row like every table and view, with no caret and no inline columns;
  its columns are in Table details.) Star or unstar from the
  row's star (always on a favorite, on hover otherwise), its menu, or
  `Ctrl/⌘+D` on the selected row. An object the loaded schema lacks stays
  listed, muted, "Not found in this connection", with nothing to open.
  The front table tab of a favorite selects its row under Favorites (opening
  the folder); a tab opened from the schema's row keeps that row selected,
  and unstarring moves the selection back to the schema's row.
  Favorites are kept per connection profile, schema and name in
  `favorites.json` in the settings directory.

## Principles

What every screen is held against, in short, is `docs/DESIGN-RULES.md`.

1. **Transparent agency** (the core philosophy; judge every agent feature
   and fix against it). Everything an agent does happens in plain sight and
   is told truthfully, both ways:
   - The user sees each agent action where it happens (its tab, terminal or
     grid, its strip, Activity), with the SQL actually sent, who ran it and
     why: agent-marked blocks, the write card, `ran_as`.
   - Nothing runs behind the user's back or behind an open prompt, and an
     agent never applies what the user is asked to decide (Run it,
     Run anyway): the write card, a run that stops at a
     blocking confirmation, `user_prompt_open`.
   - The agent is told exactly what happened: no silent or empty answer, no
     "success" for something that failed, didn't run, or still waits for the
     user; what didn't run is listed as `not_run`.
   - The user can always see, stop or take back what an agent is doing: the
     agent strip, Release, the Commit bar, and the write card that decides
     before any write runs.

   The mechanics are in HLD §2 and D16, D17, D21 and D23, and in
   `docs/AGENTS.md`.
2. **One focal point per surface** — the editor while writing, the grid after
   running. Chrome stays neutral.
3. **Say what happened, exactly** — timings in ms, real counts, server
   messages verbatim. No "Success!" toasts; the grid itself is the success.
4. **Fast is a feature** — rows stream in, the UI thread never waits on the
   network, only visible rows render, a cut-off fetch tells the server to stop.
5. **Keyboard first, pointer friendly** — every command is an Action with a
   binding, shown in menus/tooltips. In a dialog, Enter and Space press the
   focused button, Esc cancels, and Enter anywhere else never answers a
   question with yes (`jnana_ui::system::Answers`, `Question`, `YesOrNo`).
6. **Native, not web** — default cursor on buttons, real menus, resizable
   panes, no hover-only actions.

## Review against generic defaults

* First draft used a near-black background with a single electric-blue
  accent — the stock "dev tool" look. Replaced with pigment tokens whose
  hues each carry a meaning (the accent = commit/selection, ochre = warnings and
  open transactions, madder = errors).
* Dropped a planned dashboard-style "connection cards" home screen: the task
  is writing SQL, so the empty state is an editor plus a single "Add
  connection…" call to action.
* Dropped middle-dot meta strings in the status bar in favour of separate,
  divided segments.

## Panel headers (phase 21b)

Approved by the user on 14 Dec 2026 on the canvas "Jnana phase 21b: panel headers" (the JS canvases were removed in phase 24; git keeps them); the contract is in `docs/PHASE21.md` (21b). Built on 14 Dec (QA still to come).

**The rule: the connection header is the only place naming the current connection and its state.** A left panel's top says only what is the panel's own: its name, its filter, its actions and counts; the Agent panel also says the agent it is about. Nothing a panel drops is lost; the entry-points board lists where each action went.

- **PanelBar** (`crates/ui/src/system/chrome/panel_bar.rs`, in the design system, D25): the top row of the Connections, Database and Scripts panels, built once. `PanelBar::new(id, name, &filter)` takes a `PanelFilter`, which wraps the panel's own `InputState` and holds whether the field shows.
  - 32 px high with its hairline (33 px in all), on the chrome surface (`title_bar`), the panel's name at the start in 14 px 600 `foreground` with no icon before it, and kit ghost small icon buttons (16 px icons) at the end, Filter first, then the panel's own (Connections: New connection, New group, Look for databases; Database: Group and sort, Refresh; Scripts: Add folder…, Refresh).
  - Props: name, placeholder, actions, open (with its text). Tokens only; a screen passes meaning, never a style.
  - The panel is named in words, not only by the rail's selected icon.
  - The Agent panel's title section is its top instead (the sparkles mark, the agent, its state, ⋯); the hold folds into it as a muted line, and Release… is the first item of its ⋯.
  - **Agent panel rows** (19 Dec; boards `agent_kinds`: LIST, RUN, KEY). A row is a kind glyph, what it did, who beside the clock, and a second line of its outcome. It never expands: the rows show only what the boards show. A whole-file run counts "3 reads, 2 writes, 1 failed" (blue, yellow, red; a failure is said once, so no Failed mark beside it); an edit shows "+a −r". A click goes to where the entry happened (the terminal's block, or the query tab's statement with its stored results, never run again); Connect, Reconnect, Disconnect, Left, Access and Deny rows only select and have no pointer. The last statement that ran is selected by default; clicking the selected row does nothing. The transaction line runs only through spans of several entries, never beside a lone write. Boards show these states, not the navigation.
  - It replaces the panel's title row and its always-shown filter row, so it takes no more height than the one row it started from (33 px saved per panel).
- **The filter is behind a button, at every width.** Filter (or ⌘F with focus in the panel) shows a kit Input (small, cleanable, Filter prefix) over the name, focused; Esc or clearing hides it; while it holds text it stays shown, so a filtered list always shows its filter. The Agent panel's Filter button sits at the end of its hold line, and its field (xsmall, 20 px) opens over the hold text on that line with the match count at its end, and matches a step's text, state words, reason and SQL. Release… from ⋯ opens a `ConfirmPopover::anchored`.
- **The focus-ring rule.** The accent line is the kit Input's focus ring (the `ring` border). It shows only on a filter field with keyboard focus: just opened, or being typed in. A field that holds text but has lost focus has the plain border; a closed filter and the header row never carry an accent line. The accent elsewhere there is not a line: a selected row's tint, "this tab".
- **Colour and type.** No new colour. State colours keep their meanings: ochre waits and Staging, green connected, `danger` errors, violet the agent.
- **⌘F** (`FocusPanelFilter`, bound in the `ConnectionsPage`, `ExplorerTree`, `ScriptsTree`, `AgentPanel` and `TableDetails` contexts). Opens the panel's filter with focus in a left panel or in Table details (on Columns); selects its text when it is already open; keeps Find in results with a grid focused, and the SQL editor's find.
- **Tree rows.** Tables and views are leaf rows: no caret, nothing to expand; schemas and groups still do. A table's columns are read in Table details, which is the place for columns and each column's Copy name.

### Settings rows (16 Dec, board AC)

Approved by the user on 16 Dec on the canvas boards AC, AN and WC (removed with the JS canvases in phase 24). Settings pages (Preferences › Agents, the connection dialog's Safety page) are built from three design-system pieces in `crates/ui/src/system/rows/setting_row.rs` (D25), not from one-off rows:
- **SettingGroup** (`SettingGroup::new(id).title(..).lead(..).row(..)`): a titled group of rows with an optional one-line lead.
- **SettingRow** (`SettingRow::new(id, label).hint(..).control(..)`): the label and a one-line hint at the left, the control at the right, one spine for the whole column. Longer explanations are not hint text; they sit behind an InfoMark.
- **InfoMark** (`InfoMark::new(id, text)`): the ⓘ that holds the longer explanation (for example "What agents can do" in the Agents header).
- `NumberSetting` has a Reset that puts the default back.
- The agent write card (board WC, in the terminal) is a card, not a settings row: "{agent} wants to write in {connection}", the reason, Deny, Allow with Always allow writes in its menu, and an Autocommit tick. Its colour follows the terminal blueprint. It takes no key until the keyboard is put on it (a click, or Tab to a button): then ↵ allows and Esc denies, and only then are those hints drawn. Always allow has no key. The same holds for every question of an agent's (docs/AGENTS.md, "A card takes no stray keys").

## Connection tab bar

(History: phase 21 replaced the connection tabs with the connection header
and one tab bar; see "Documented tab-strip sizes" above. What follows is how
the strip was designed.)

The connection tabs answer one question at a glance: *which database am I on,
and does it matter?* Running a statement on the wrong database is the costliest
mistake a SQL client allows, so the bar spends its colour only there.

- **Environment is a property of the connection** (None, Production, Staging,
  Development, Local), chosen on the connection dialog's first page, where
  New guesses it from the host (a loopback host is Local) until one is chosen.
  That page (board `connection-form`) holds everything needed to connect and to
  recognise a connection, without scrolling, ordered by importance: the Address
  line, engine, host, port, database, user, password, then environment,
  read-only, name, group, colour; one band on the footer. From the start of a
  Test or Connect, and after it, a log of the connection's steps (`StepLog`)
  stands where name, environment, group, colour and the band are: each step with
  its time, the failed one with its reason, the server's words and one fix; the
  failed step's page is marked in the list. Hidden, or once a field changes,
  the fields are back.
- **Production** carries the word "Production" in the danger colour on its tab, and while
  it is in front a 2 px danger rule runs across the whole window under the title
  bar — the one bold element. **Staging** carries a warning tag. Development and
  Local stay neutral.
- **State on every tab**: a filled dot when connected, a ring when
  disconnected, a spinner while connecting, the error mark when it failed or
  the server dropped it; the words (and the error's first line) are in the
  tooltip. A tab that is down shows a Reconnect button next to its close
  button; the tab's menu offers Reconnect in any state and Disconnect while
  connected.
- **Two looks of tabs, no third** (the user's ruling): the window's, whose tabs
  are opened, moved and closed (connection and query tabs: GPUI Kit's standard
  tab, each with its close button), and the result bar's, for the fixed places
  inside a panel or a page (`ResultStrip`, and `SheetTabs`: Table details'
  Columns · Keys & indexes · DDL, Edit schema's sheets, Preferences ›
  Terminal's engines). Small sets of choices in forms (engine, environment,
  connect with, appearance) are radio groups, not tabs. The engine and target
  are in a query tab's tooltip, not on it.
- **Same metrics in every row**: default tab size (32px row) in all three bars,
  each bar full width with one bottom hairline. The sidebar's filter row has
  the same height and hairline, so the header reads as one band.
- **Close on demand**: the tab in front always shows its ×; the others show it
  on hover, in a slot that keeps its width so labels never shift. "+" is the
  same xsmall ghost button in every row.
- **Counts and environment words** sit inside the tab's text, right after the
  label (small, muted or environment colour), never as separate chips.
- **Toolbar**: shortcut hints inside buttons are plain faint text, not key
  caps (as in the Claude desktop app's menus); Cancel uses a stop glyph that
  can't be read as a checkbox. The production line replaces the title bar's
  hairline instead of adding a second one.
- The "+" menu names production and staging connections before they are opened.
- **Panes, after the Claude desktop app**: the output (Results / Messages /
  Activity / Plan) is a bottom panel whose tab row ends with the receipt and
  two controls, maximize/restore and hide/show; a hidden panel keeps its tab
  row docked at the bottom, and a run or a click on a tab brings it back.
- **Location row** under the query tabs reads like a file path,
  `connection / database`, earlier parts muted.
- Query tabs carry a file mark (a spinner while running). The sidebar filter
  reads "Filter, or ? to search": "?" opens the palette. A table with a query
  tab open carries a small accent dot in the sidebar.


## v2 phase 1 (built from the approved canvas "Jnana v2 phase 1")

- Table details at the right edge (⌘I, toolbar toggle; docs/PHASE38.md): the table's name is the button that chooses another (⌘⇧I); Columns · Keys & indexes · DDL, with a Filter button at the tabs' end on Columns (the field opens in the tabs' place, the button pressed meanwhile; a second press, Esc or ✕ closes it, as another table does) and Copy all column names beside Refresh in the header (the user: no filter line of its own); "Frequently used and pinned" fixed over "All columns", both headings folding (from 12 columns on, or wherever a column is pinned; no use counts shown); the chosen column whole at the foot. It is about the table of the tab in front. A table chosen in it (its list, a foreign key, "Table details" in a menu) shows until another tab comes to the front or a key is followed in the tab; no strip says so, the head's name does. Resizable, 340px default.
- Location row: `connection / database / schema ⌄`; the schema menu shows the exact switch statement. Right side: Explain, Run, Run file. Format SQL (⇧⌘F), Wrap long lines and Find in SQL stand in the editor's own top right corner (`EditorTools`, board `editor-tools`) while it has the keyboard, fade away when it leaves, are gone while the caret's line reaches them or Find is open; a click leaves the keyboard in the editor. A naming note stands left of them.
- Output panel "⋯": Dock bottom / right / fill (⇧⌘\ dock, ⇧⌘M maximize, ⇧⌘J show/hide). ⌘J stays Activity (since phase 29: Show activity).
- Title bar: sidebar toggle, Back / Forward through visited query tabs (Alt+←/→; ⌃- / ⌃⇧- on macOS, since ⌘[ ] indent in the editor). Phase 21: ⌘[ / ⌘] are Back / Forward (the editor's indent keys were already taken back), ⌃- / ⌃⇧- stay as aliases.
- Query tab menu (chevron): Rename… (F2), Duplicate, Move to connection, Copy SQL, Close other tabs, Close tab. A table tab is named after its table and can't be renamed (Rename is greyed). A terminal tab in front has the same chevron: Rename… (the same dialog; empty goes back to Jnana's number), Close tab.
- A run finishing out of sight puts an accent dot on its query tab (and connection tab) until seen.
- Status row over results for multi-statement runs or warnings; opens to one line per statement.
- Empty states are command lists with shortcuts; no connection lists saved connections.
- Sidebar: Favorites, Recent, schemas; row "⋯" menu; Group and sort (by schema/type, by name/size).
- Pane layout is remembered in `layout.json` beside the preferences.
- The panels follow the work (HLD D36): a table tab opens the Database view and Table details, a query tab the Scripts view, an agent's step the Agent page; a panel the user picks or hides stands until the tab or the worker changes, and an automatic opening is not remembered. With no connection open when Jnana was left, it starts on Connections. Each connection keeps its own panels: a fresh one shows an empty query tab beside Database, any other comes back as it was left.

## Table tab parts (phase 22, board DS22)

- Where the commands stand (phase 36, board `table-result-bar`, replacing TT3's path row): Edit, Raw, Copy with ▾ and Export… at the right end of the result's tabs; run time, find and what was copied on the line under the rows. A table or view tab has no path line (the user, 1 Jan 2027): it starts with its query line, which with the result's tabs stands level with the connection's box, a bar each. Its label names the table (with the schema in front while another schema's table of that name is open), its tooltip and accessible name say "orders in shop"; Show schema and Open as query are in the tab's menu, the Database tree and the palette. "Read-only" stands in the status bar after the connection's name and Production or Staging, in every tab kind, and on a query tab's path line. Copy turns into a green tick. A query tab does the same, with a hairline and the panel's ⋯, size and fold after the commands; a bar under 30 rem keeps Raw and Export in ⋯, under 20 rem Edit and Copy too.
- Bar buttons (`IconButton::in_bar`, every bar and panel head) are 24 px squares, icon only, and never change size: no label slides out. Name and shortcut sit in the tooltip (the kit's usual delay); a disabled button gives its reason there.
- Anything that turns or slides while work goes on is drawn at 30 frames a second at most (`ANIMATION_FPS`): the library's `Spinner`, `busy` and `ProgressBar`, never the kit's `Spinner`, `Button::loading` or indeterminate `Progress`, which ask for every screen frame and can stall the window.
- Foreign keys (board `foreign-keys`): a key column's header says where it leads after its type; cells at rest carry nothing, and the pointed and the selected one show an arrow at the left end (⌄ where rows point to the value). Once a key is followed, a trail over the query names each table on the way.
- The docked Activity panel is gone (phase 29, below).
- The query block (`QueryBar`, board `table-query-bar`) sits above the tab row on one line: Views, the table query read-only in SQL colours (no label, box or caret), then Filter, Limit and Run at the right end; one hairline under it. Filter carries the number of conditions and holds, in its popover, the sort, grouping and hidden columns (`SetLine`) over the conditions. Run's dot is the one "not yet run" mark.

## A cell's whole value (board `whole-value`)

- ⇧↵ (Shift+Enter) on a cell of a tab's grid opens and closes a panel docked under the rows (`DockedPanel`, its height dragged and kept with the tab's other docked panel). It also opens from the button at a cut cell's end, a double click on a cut cell of a grid not being edited, the cell's menu, the palette and View. It follows the chosen cell.
- Read: the value as the server sent it, wrapped (Wrap turns it off); JSON can be laid out (whitespace only; Copy gives the value as sent); NULL, empty and a value that isn't there are said; a very long one shows its first 262,144 characters, then "Show all". A grid that can't be edited says why under the value.
- Typed into: a value of several lines or over 80 characters, and a break typed into an open cell, are edited here. There ↵ (⇧↵, ⌥↵) is a new line, the value's own line end, and ⌘↵ (Ctrl+Enter) keeps and goes back to the cell, running nothing; ⌘⇧↵ does nothing. A number, date or true/false value keeps on ↵ as in its cell. Tab, ⇧Tab and Esc are the cell's. The header says the keys while typing. In an open cell ⌘↵ keeps, runs the table query and stays on the cell. It is the same field and pending change as the cell's; closing, choosing another cell or scrolling keeps what was typed, Esc takes it back. The changes' bar (Commit, Roll back) shows as soon as a first change is being typed there.
- A value over 262,144 characters doesn't open for typing by itself (↵, F2, a double click, a typed letter): the panel reads it and offers "Edit all of it". Its length is told in bytes.
- Rows with the keyboard keep it over a table tab's re-run however long it takes: the tab holds it meanwhile, arrows pressed then move the cell once the rows are here, and it goes nowhere the person hasn't put it: rows that arrive while it is in the palette or another tab take it when it is back, and after a Stop or a failed load the next rows do. ⌘F opens Find while the rows load (Filter, Limit and Esc work as ever). Letters typed while the rows weren't there never run on into a cell. After a letter typed with no rows (or no chosen row) to take it, letters, Space, every key that changes data, ⌘Z and ⌘⇧Z do nothing until a pause, a click, an arrow or Esc. A run cancelled or failed keeps the keyboard and the chosen cell for the next one. ⌘J to Activity and back gives the keyboard to the rows again if they had it. With no cell chosen (after Esc, a row that is gone, a re-run of a table without a key), an arrow starts at the place last chosen; only where none was, at the first row's first cell. A key that changes data (↵, F2, ⌫, ⌘⇧N, paste) held since the load does nothing on its repeats; ⌘↵ acts every time, except its own repeats after it kept a text from the panel; a repeating letter never types over a cell.
- An open panel stays over a table tab's re-run, filter, sort and Commit, on the same row (by key) and column, else on the chosen cell. Selecting all of a value read and copying takes the value as sent, not the part or layout shown.
- Terminal blocks and Activity have no panel.

## Activity beside the results (phase 29, board `result-activity`)

- The output of a query or table tab is one tab row (`ResultTabs`): Activity pinned at the left, then one tab per result of the last run, then Plan; the receipt and commands stay at the right end while a result is in front.
- Activity is drawn as the Terminal is: one `LogBlock` per statement, oldest first, newest at the bottom, no prompt. The two share one set of block parts.
- A result in Activity shows its first 5 rows as the engine's client prints them (widths from those rows, without the client's count line), then the row count and Open; it is never opened out there (board `activity-open`). It has no Grid | Raw: Open gives the grid. The Terminal shows 10, then "Show all".
- A new Terminal result shows as Raw; Grid is one click away on its own Grid | Raw, which is kept with the block. A block saved without a view stays a grid. Result tabs and table tabs are grids.
- Open stands only on a result with at least one row; nothing marks its absence. It chooses the latest run's tab, or adds a read-only tab after the run's ("from 18:42", a close button) that stays until closed. Kept in part: "500 of 10,000 rows kept", and Run again for a read.
- In Activity ↵ on a chosen block opens its result (its menu when it has none); Shift+F10 opens the menu.

## A statement and its result as one unit (board `statement-unit`)

- Every line of a block is a 22 px row: the head, each statement line, the grid's header (two lines with column types on) and the result's last line. Nothing is apart inside a block; one hairline with equal space (0.4 rem) parts blocks. No cards, no new colours.
- A result's last line in the Terminal: "Show all" or "Show less" at its left when there is one; at its right end the row count, then Grid | Raw, also in Raw. Narrow, the count gives way, never the switch. With no rows the count is said once, under the grid's header. In Activity: the row count and Open.
- An opened result in the Terminal also has "Show less" on its head. An agent's reason has a line of its own.
- A long query folds in the Terminal (board `terminal-long-query`): from 16 drawn rows at the pane's width it shows 8 and "Show all N lines" ("N characters" for a few very long lines); opened, "Show fewer lines" under it and "Show less" on the head. The block's menu has "Show all lines" / "Show fewer lines". The line that failed stays in sight with its number. Whole: a query still typed, one Jnana asks about, and the SQL on a card waiting for Allow. Copy takes the whole query. Open state is per block, in memory. Neither folding nor opening moves what is at the top of the view.
- SQL is one size everywhere, the editor font size preference: 12.5 px on a 22 px line, growing with a larger size. Both editors, the Terminal's prompt and statements, Activity, a table tab's query. Results keep theirs.
- ⌘J ("Show activity") goes to Activity and back. Esc closes nothing there: it cancels the run.

## Results: raw view and copy (approved canvas "Jnana results: raw view and copy")

- Raw (Ctrl+Shift+R) swaps the grid for selectable mono text in one of six formats: text table (psql style), CSV, tab-separated, JSON, Markdown table, SQL INSERT. The same text is what Copy puts on the clipboard.
- Copy (Ctrl+Shift+C): all fetched rows or the selected rows, in the remembered format, with column names and NULL options; the button confirms "Copied N rows as <format>".
- Rows are picked with Shift+click (range) and Ctrl/⌘+click (toggle); Esc clears. The right-click menu has Copy cell, Copy N rows, Copy column, Copy N rows as ›.
- Grid matches the mockups: 30px header without column dividers, 12px mono data, no row hairlines (`table.row.border` is transparent).
- Copy and Raw cover the fetched rows (up to the row limit); Export shares the same format code.
