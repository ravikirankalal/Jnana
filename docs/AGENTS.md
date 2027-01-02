# Agents over MCP

AI agents such as Claude Code can use Jnana over MCP in every build. Approved design: the canvas "Jnana phase 8: agents (MCP)".

This is not the debug test driver (docs/AUTOMATION.md), which can click and type anywhere in the window. An agent gets a small set of tools. It works in terminal tabs of its own, which the user can watch, and as a guest in the user's terminals and query tabs, within what the user allows: reads run, each write asks (unless the user chose Always allow writes for that agent), and a read-only connection refuses writes.

## For the user

1. Turn on **Preferences › Agents › Let agents connect**. It is off by default; while it's off, Jnana doesn't listen.
2. Connect the client once. For Claude Code:
   ```
   claude mcp add jnana -- /Applications/Jnana.app/Contents/MacOS/jnana --mcp
   ```
   Preferences shows this command with the path of the running Jnana, and a Copy button. Other MCP clients start the same command over stdio.
3. The first time a client connects, Jnana asks once ("Allow {agent} to use Jnana?", Esc says no, ↵ allows):
   - The dialog names the client and the program it really runs from, so you can check that you started it.
   - It says what the client will be able to do: "It can read any connection; each write asks you."
   - Allow it or not. Allowed clients are listed in Preferences › Agents, where they can be removed.
   - There is no Agent mode and no per-connection turn-on (removed 16 Dec). After the first Allow, every connect of that client is told, never silent: a "{agent} connected" toast while Jnana is in front, or a macOS notification while it is behind.

### Every write waits for COMMIT (23 Dec)

The user's rule: an edit does not go without COMMIT, whether you or an agent runs it, on every engine and connection. Where anything below says otherwise (the Autocommit tick, an agent's Autocommit mode, `set_autocommit`, `autocommit` / `card_autocommit` in answers, a COMMIT Jnana appends), this section wins.

- **There is no autocommit.** A write leaves a transaction open. Yours waits in the Commit bar; an agent's own stays the agent's (no Commit bar), its answer says it is not committed, `next: "COMMIT"`, and its COMMIT or ROLLBACK runs without a second card. A read-only connection still refuses writes. Leaving never commits.
- **Calls that still ask for autocommit are answered.** `set_autocommit` and an `open_terminal { autocommit }` argument are told in one sentence that writes wait for COMMIT (`autocommit_refused` on `open_terminal`, which still opens).
- **What can't wait is said before it runs.** A statement that commits by itself (DDL on MySQL and Oracle) is saved at once: the card says so. PostgreSQL VACUUM, CREATE INDEX CONCURRENTLY, CREATE DATABASE and the others that can't run in a transaction take effect the same way: the card says so (you are asked first when you run one), they are sent as they are, and while a transaction is open they are refused. MySQL `SET autocommit = 1` is refused, and psql's `\set AUTOCOMMIT on` is not supported.
- **A read pays no round trip unless it could write.** A plain read whose every function call is a listed built-in that doesn't write goes without the read-only transaction (MySQL adds the closing ROLLBACK); any other read runs inside one, and if it tried to write the error says to run BEGIN first, then it waits for COMMIT. A view that hides a writing function is not caught.
- **Automatic rollback.** A transaction left idle is rolled back after the connection's Auto-rollback time (5 minutes by default), counted from its last statement. The user can start that time again with "Keep open 5 min" beside the countdown; an agent has no tool for it, and nothing is sent to the database.
- **A table tab's edits** run as the user makes them, in one transaction the grid opens; the strip's Commit or Roll back ends it, and a failed edit rolls all of it back.

### No access levels, one write card (16 Dec)

On 16 Dec (the user's call, canvas boards TB, AC, WC, AN and WC again) the access levels went, the write cards became one, and Agent mode and the Confirm commits setting were removed. Where an older bullet below says otherwise, this section wins. Bullets below that this section replaces are marked "before 16 Dec".

- **No access levels.** "Access by environment" and each connection's Agent access are gone, and so is Edit connection's Agents field. On every connection, Production included, an agent's reads run at once and each of its writes asks on the card, unless you chose Always allow writes for that agent. The one limit is the connection's own **Read-only** switch (Safety), which keeps agents, and you, to reads: a write is refused there and the agent can `ask_to_run`. Saved access settings are ignored when read and not written again.
- **No Agent mode (board AN).** A client asks once, on its first connect (see "For the user"); there is no per-connection turn-on, no Agent mode switch, no Activity line "{agent} is always allowed", no Preferences column for it and no macOS "asks to turn on agent mode". Every connect after that shows "{agent} connected" (a toast, or a macOS notification while Jnana is behind). `needs_user` now carries only `allow_client` and `dialog_open`.
- **Agents work in any tab.** An agent has its own terminals, and it can also run, list tabs and ask for approval in your terminals, as a guest: its name is on its card and on its blocks. In query tabs an agent's write has no tab gate; it is asked like anywhere else. `ask_to_run` is no longer the way into your tabs (see "ask_to_run" below).
- **One Write card.** Every write gets the same ochre card, "{agent} wants to write in {connection}", tagged Write, and the reason. Buttons: **Deny**, **Allow**, and **Always allow writes** in Allow's ▾ menu (keys: see "A card takes no stray keys"). Writes are INSERT, UPDATE, DELETE, MERGE, TRUNCATE, CREATE, ALTER, DROP, RENAME, and code blocks (DO, PL/SQL, CALL/EXEC): there are no Edit, Delete, Schema change, Code block or Production cards. On Production the card is the same, and no name is typed. The card says what Allow does: the write waits for the agent's COMMIT, or, for a statement that commits by itself, is saved at once. While the card waits, the terminal's prompt is hidden, unless you were at it (or it held text) when the card came: then it stays, with your keyboard and words. Once you answer, the card goes and the outcome stays in the block's state.
- **A card takes no stray keys (the user, 23 Dec).** Nothing an agent does moves the keyboard out of an editor, a cell or a prompt you are typing in ("typing": the keyboard is in a text field and a key was pressed in the last 5 seconds), and no question of an agent's is answered by a key meant for something else.
  - **Write card:** no key until you put the keyboard on it (click it, or Tab to a button); clicking elsewhere takes that away. Then ↵ allows and Esc denies, and only then do the buttons show those keys. Always allow writes has no key.
  - **ask_to_run:** never put over text in your prompt (the call is refused). ↵ in the prompt runs it only after you click the prompt or the Run box; until then ↵ does nothing and Run shows no ↵.
  - **delete_file:** the card takes no focus. Esc is Don't delete only with the keyboard on the card.
  - **"Allow {agent}?":** a dialog takes the keyboard, so it doesn't open while you are typing (the hello answers `needs_user`, `needs: "user_typing"`). Once open, ↵ answers only on a button you focused; Esc is Don't allow.
  - **Tabs:** a tab an agent opens or works in stays in the bar while you type elsewhere, and comes forward on its next call after you pause.
- **One grant, "Always allow writes", Jnana-wide.** It is one switch per agent (Preferences › Agents), not per connection: it covers every write above on every connection, Production too. It still never covers GRANT and REVOKE, users, roles, session or system settings, or the other transaction control. Per-connection grants, and grants for edits, deletes, schema changes and commits saved by older versions, are dropped when preferences load, never widened to every write. The only per-connection limit is Read-only, for everyone.
- **No Always allow of your own.** The SQL editor's and terminal's "Always allow my commits" and the "My commits" switch are gone; old entries load and are dropped. Your own safety questions (Run anyway for an every-row UPDATE or DELETE, DROP, TRUNCATE, a statement that commits by itself) stay yours. They never apply to an agent's statement: the write card, or Always allow writes, decides. The per-agent switches for those questions are gone.
- **Commits.** An agent's COMMIT and ROLLBACK never ask, and there is no commits grant: the write you allowed carries permission to commit it, including a DDL statement's own implicit commit. The one exception is a COMMIT that would end a transaction that also holds your writes: it waits for your Commit or Roll back. **While a transaction that isn't the agent's own is open in a tab (yours, or both of you wrote), the agent runs nothing in that tab**, whatever the text (a failing read aborts a PostgreSQL transaction too): `run`, `explain`, `export` and `run_file` send nothing into it and say to use a terminal of the agent's own, or `wait_transaction`; a write in a terminal may wait on its card and goes only once you have ended yours; `wait_transaction { rollback: true }` is refused, aborted or empty as it may be. A mere read of yours outside a transaction opens none, so it blocks nothing. **Any statement you run in the agent's own transaction, a mere SELECT too, makes it yours** (no reading of the SQL): the agent is told "The user ran a statement in this transaction: it is theirs to commit or roll back now", and the Commit bar shows while it waits for you. What you type and don't run, Jnana's own reads (explorer, details) and the terminal's settings commands change nothing. Table tabs keep their own rule.
- **No Confirm commits setting.** It left the connection dialog, and every write now waits for COMMIT (23 Dec); an old profile's value is ignored. The connection dialog's page is "Safety" (Read-only, sessions and results on this connection), one group with no agent settings.
- **Preferences › Agents (board AC).** Header: "Agents" with an ⓘ ("What agents can do") and **Let agents connect** (a switch at the top right). Then one **Agents** table: a row per allowed agent with its **Always allow writes** switch (and since when it is on), and Remove; the foot adds Jnana to Claude Code. Then **While agents work** (Notify me when an agent waits, Bring Jnana to the front, Terminals per agent per connection) and **Code runs** (the four limits, each with Reset, and Saved code with Clear…).
- **ask_to_run, and ask_user (removed).** `ask_user` is gone for good. `ask_to_run` is only for when the agent wants you to run something yourself: the statement goes into your front terminal's prompt (or the terminal it names) with its reason in a box under it, with one **Run** (↵ once you have clicked there). The run is yours, so no agent permission applies to it, only your own rules (your Commit and your questions); the block reads `-- written by {agent} · run by you`. If you don't answer in time, the box goes and the agent hears `not_run` with `no_answer`, never "waiting" (the wait is 5 minutes by default, or `wait_ms`, and Activity states it). Calling again with the same SQL while it is open waits on the same ask; `async: true` returns a request that `wait { request }` collects. By default the agent runs its own statements with `run`: reads at once, writes on the write card.
- **Waiting on your lock.** An agent statement that sits behind a row lock held by your own open transaction (a query tab or terminal of yours on the same connection) shows as waiting for your Commit: header line 2, the status bar, the Agent panel's "Waiting for you", the notification, the Commit bar naming the agent, and "Waiting for you" in the block's margin, with the ticking clock (◷ and the time) on a line of its own under it, where the margin has room. Every one of these says the agent by its registered name (see "One agent name" below). Jnana checks once a second after the first second (PostgreSQL `pg_blocking_pids`, MySQL and MariaDB lock waits, which need the PROCESS privilege, and Oracle `blocking_session`). A blocker that isn't one of your open transactions, a session outside Jnana for example, is never named: the statement stays "Still running". The wait ends when you commit or roll back, or the statement ends or is cancelled, and the run's answer says it waited.
- **Typing speed.** An agent's statement types in over a time that grows with its size: 0.5 s for one word, 1 s for one line, 0.25 s more per extra line, 2 s at most.
- **No agent action starts while you are deciding (commit db5932d; your rule: the agent may do nothing outside Preferences while it is open, and the same for any overlay or prompt).** While one of these is open in the window, every agent tool that acts holds at its start, in every tab and connection: a prompt in a tab that waits for you (a write card, a Run box, Jnana's question such as Run anyway), the first connect's Allow dialog, the Connections popover, or any dialog or sheet (Preferences, the palette, the connection dialog, a merge, a confirmation). The Commit bar is not a prompt and holds nothing. Only calls that read what the agent already has still answer: `register`, `list_connections`, `list_tabs`, `read_terminal`, `read_file`, `recent_runs`, `requests`, `wait`, `wait_transaction`, `history_search` and `check`, and `stop`, which ends what is being decided on. Everything else (`run`, `run_file`, `open_terminal`, `ask_to_run`, `describe`, `explain`, `save_file`, `batch` and the rest) waits. A run already going on finishes: only a call's start holds. When you are done, the call goes on as usual, under whatever you changed meanwhile (its checks run after the hold). If its wait ends first (120 seconds, or the call's `wait_ms`), nothing ran and the answer is `needs_user` with `needs: "user_deciding"`, `open` (what is open, such as "Preferences is open" or "a write card is waiting in Terminal 2"), a `message`, `not_run` (the SQL, file, terminal or connection of each step that did not run; a `batch` lists every step) and `retry_after_ms`. Meanwhile the agent shows as waiting, in words that say what for ("Waiting for you to close Preferences", "Waiting for your answer in Terminal 2"), on header Line 2, in the status bar and in the Agent panel; they go back to what they were when the wait ends. `user_prompt_open` is no longer the main path (see Blocking confirmations).
- **The hold, as built (Run 9, commits d31e8be to a7bc0b0).**
  - What holds: a prompt in a tab, the first connect's Allow, Preferences, the palette and every other dialog or sheet, the Connections popover and the connection menu (the ⌄ menu), the Release question, and every dropdown menu (the tab menu, an agent's ⋯, Explain…). Right-click context menus do not hold.
  - `codemode` itself is not held. Each tool call made inside its code is: with the `wait_ms` (or `wait_s`) its code gave, else as long as its run lives. The same goes for a step waiting on a card, a handed-over statement or a Commit. `not_run` lists the step by name.
  - A held call whose wait ends answers `needs_user` / `user_deciding` with `open`, a `message`, `not_run` (each step's tool, statement, terminal and connection) and `retry_after_ms`.
  - A call that did wait and then ran carries `held_ms` and `held_for` ("you to close Preferences") in its answer. Its block's time and tooltip start with "7.3 s waiting for you to close Preferences", before the server time.
  - The waiting words show in the status bar, the sidebar and the terminal's agent strip, as well as Line 2 and the Agent panel.
- **Sessions that say goodbye.** An agent that closes its MCP connection for good frees its name and its connections at once. A dropped socket keeps the 15-minute grace.
- **Also in this pass.** Terminal transcripts are saved in the background, 500 ms after the last change (and before quit), so a big result no longer freezes the window. Blocks out of view draw as spacers, and the clock ticks once a second and stops when idle. A table tab's path shows the table's own schema, not the session's. `activity_read` (the automation tool) gives an agent's statement the agent's registered name as `origin`, never "you". PostgreSQL user-defined types (enums, composites, domains and their arrays) are named in results.
- **One agent name.** Wherever Jnana says an agent, it says the name the agent registered ("Qa23Bot"), never its program's name ("Claude Code") and never "The agent": the lock-wait line, the write card, an ask, a block's header, the Commit bar, Activity. That holds for a guest working in your own terminal too: the app gives the terminal the guest's registered name before its first run, card or ask there (commit c669644). Where no name is known at all, the word is "Agent".
- **Tabs reopen in their place.** ⌘⇧T puts a closed tab back where it stood in the bar (counted from the first tab), not at the end; a place past the end goes last. A table tab that is already open is only brought forward.
- **Smaller changes.** Agent names survive resume and restore. The status bar names the front connection's wait first. Preferences takes the keyboard when you click a section.
- **Built (commits 14cf242 to 0ce7535, boards AC, AN and WC approved):** the redesign of Preferences › Agents and of the connection dialog, no Agent mode, and the crisp write card above. New shared pieces for settings pages: `SettingRow`, `SettingGroup` and `InfoMark` (`crates/ui`).

### Answers tell the truth; leaving; dead links (18 Dec, QA Run 11b)

Built on `fix/agent-truth` (commits 09cbf49, 4ebc5c3, 635d085 and the changes after them; board AG approved 18 Dec).

- **A failed statement is said at the top.** An answer never says `completed` (or `done`, `ok`, `ran`) when a statement or step in it failed or was refused. `status` is `failed` when every statement of `run`, `run_file` or `ask_to_run` failed, and `completed_with_errors` when only some did. The answer adds `failed` (how many) and a one-line `message` ("1 of 3 statements failed: ERROR: column "status" does not exist"). A status that already says what happened (`cancelled`, `declined`, `needs_user`, `running`) stays, with the line under `failed_message`. The blocks keep their own detail.
- **One rule for every answer, code runs included.** `failed` when every step or statement failed or was refused, `completed_with_errors` when only some did, never `completed`. A code run that ran to its end answers the same way, with `failed` and `message` ("1 of 3 steps failed (step 2): …", or "(step N first; see steps.not_done)" for several). The run's line on the Agent page says it too: "Code run c170 completed with errors · 1 of 2 steps failed", or "Code run c171 failed · 2 of 2 steps failed".
- **A clean goodbye ends the session at once.** Its name, its connections and its terminals are freed, and Activity says "{agent} left". The one exception is a connection where the agent has its own transaction open: only that connection stays held for the 15-minute grace, so the agent can resume and end it; the header and pill say "{agent} left a transaction open on {conn}", and the detail says its terminal and transaction become yours at the grace's end unless it resumes (Release… hands them over now). A drop (the socket goes with no goodbye) keeps everything for the 15 minutes, and Activity says "{agent} dropped · can resume until HH:MM". The bridge now says goodbye when it gets SIGTERM, SIGHUP or SIGINT, as it does when stdin closes, so an MCP client that ends it with a signal is a clean leave.
- **`name_taken` for a resumable session** says it plainly: "OrdersBot left at 14:02 and can resume until 14:17; call resume with its session token", with `left_at` and `resumable_until` in `extra`. It never names another agent.
- **Connection truth.** A terminal's link has a state, `link_state()`: Open, Lost (the server ended the session or the network dropped), Connecting, Closed (not opened yet) or Failed (the last open failed, with the database's words). `run` on a Lost terminal reconnects first and then runs, in plain sight (the terminal's strip, a transcript line per attempt, the status bar and Activity; see "`run` reconnects by itself first" and "What the user sees" below); its answer adds `reconnected`. The tools that do not reconnect by themselves answer at once, sending nothing: `open_table`, `run_file`, and a `table_read` that needs a new fetch get `not_connected` (Lost) or `reconnecting` (Connecting), with `message`, `retry_after_ms` and `not_run` (the statement, "not connected: nothing was sent"); a lost terminal's new session is opened for the next call. `run` gets the same answers only when its reconnect fails or isn't made (a refused password, a failed open, a password to give), and `reconnecting` still applies to a terminal that is already being reconnected (by the connection, another agent, or the user's Reconnect or Retry). The exception is `table_read` on rows already loaded in the tab: it still answers with them, adding `connection_status` (`not_connected` or `reconnecting`) and a `note` ("connection to Shop is lost; these are the rows loaded at 14:02"); only a read that needs a new fetch gets `not_connected` or `reconnecting`. A session that is being reconnected (by the connection, an agent's `reconnect`, or the user's Reconnect or Retry) is never Connected: its link is Connecting, so every call on it answers `reconnecting`. What the user sees of the same states is told in one set of words everywhere (HLD, D30): Session lost (Reconnect), Not answering (Retry), Password refused (Enter password…, Retry), Can't connect (Retry), Not connected (Connect), Connecting… and Reconnecting…; the switcher shows the connection's own state and counts lost sessions ("1 session lost"), and the status bar follows the tab in front, a terminal included. Connecting ends at 25 s (the clock no longer restarts on each poll), and a lost session shows as not connected in the header and prompt and refuses runs.
- **Dead links are noticed.** TCP keep-alive (idle 15 s, probe every 5 s, 3 probes; SSH tunnels every 10 s) on PostgreSQL, MariaDB, Oracle and SSH finds a link that died silently in about 30 s on a direct link and about 30–40 s through an SSH tunnel. A statement that was running on it ends with its outcome unknown ("The connection … was lost while the statement ran: it may or may not have run"), and Jnana never re-runs it. Esc frees the terminal within 3 s when the cancel cannot reach the server.
- **`open_terminal { focus }`** (default false) never moves the user's view: the new terminal opens behind, and the user's front connection and tab stay. `focus: true` brings it to the front. The terminal carries the agent's registered name from its first row.
- **A call's answer holds only its own blocks**, never one the user typed meanwhile, and a block the user typed never takes an agent's name.
- **The Agent panel after the agent leaves (board AG).** Once an agent has connected during this run, the Agent icon and panel stay on every connection, with the rail icon grey while no agent is connected (blue marks only a live agent). On a connection with no agent steps the header says "No agent here" and, as its line, who is connected where ("Qa3Bot is connected, on Maria"), "No agent is connected", or "No agent has connected yet"; before any agent connected, ⌘⇧A (or the palette or a toast) opens the panel's empty state, "No agent has connected yet". After an agent leaves, its steps stay under "{agent} left" with its time and step count. A step keeps its outcome (Failed, its time) after its terminal closes. The run-line words are the two above ("completed with errors", "failed", with the count).

### One prompt, one transaction (Phase 19)

Phase 19 (`docs/PHASE19.md`) replaces "Allow, then Commit" with one decision. Where an older bullet below says otherwise, this section wins (and the 16 Dec section above wins over both).

- **One prompt per kind (Phase 19; one Write kind since 16 Dec).** An agent's write waits on one card. The card says who, what and where ("RaviBot wants to write in shop-dev"), ochre, with its word, Write. The statement, its name and its step are on the agent's line above the card. Phase 19's Edit (ochre), Delete (red), Schema change (violet), Code block (cyan) and Production (red, name typed) kinds were merged into it.
- **No dry run (removed 19 Dec 2026, the user's decision; before that Jnana no longer ran one on its own from Phase 19, 13 Dec).** Nothing of the agent's write runs before your Allow (or Always allow), on any connection, Production too. The `dry_run` tool and any `dry_run` argument are gone: a call that still uses one is told "dry_run no longer exists in Jnana; run the write, and the user decides on the approval card" and nothing runs. An agent learns a write's risk from `check`, and the user decides on the card. A `BEGIN … ROLLBACK` you type yourself keeps the usual Rolled back look.
- **An agent commits the way you do.** Allow and Always allow let a write run; since 16 Dec the write you allowed also carries permission to commit it, so the agent's COMMIT never asks. The write opens the agent's own transaction (`transaction: {open: true, opened_by: "agent", waits_for_user: false, next: "COMMIT"}`), with no Commit bar and no card for its COMMIT, and the agent ends it with COMMIT or ROLLBACK (one write and its end read as one block). Jnana appends no COMMIT. An agent never gets a Commit bar. A transaction the agent opens itself (BEGIN) is its own to end too (the user's decision, 13 Dec): the user gets no Commit bar for it, the agent's later writes go into it, and its own `COMMIT` or `ROLLBACK` runs and ends it (never held for the user), answered with `blocks` and `transaction: {open: false, ended: "committed"}`. While open, its `transaction` says `opened_by: "agent"`, `waits_for_user: false` and `next: "COMMIT"`. Jnana's automatic rollback of idle transactions still applies. A transaction the user wrote in stays the user's.
- **An agent works in your transaction (2 Jan 2027, #282).** One connection holds one transaction. While yours is open in a terminal, the agent's statements join it: plain reads run; everything else, COMMIT and ROLLBACK included, asks on the ordinary write card unless its writes are always allowed, and then runs at once. A COMMIT or ROLLBACK ends your changes with its own. BEGIN isn't sent (the agent goes on in the open one). Files and table tabs keep their wall: nothing of an agent's runs into your transaction there.
  - The bar stands while you and an agent are both in it, and counts whose changes are whose. Afterwards a line says who ended what of whom; after an agent's ROLLBACK your statements are listed "To run again".
  - `close_terminal` is refused while anything of yours is in it.
- **The card's buttons (13 Dec: Deny · Always allow · Allow; since 16 Dec, board WC):** Deny, Allow, and Always allow writes in Allow's ▾ menu. Always allow covers writes, Jnana-wide.
- **Confirm commits** (before 16 Dec; the setting is gone, and every edit waits for COMMIT) was about your own transactions only. There is no Commit bar for them (canvas P1, P3, TX1): the prompt margin keeps its transaction tag, with a muted line under it ("2 writes · 3 rows", "writes not counted"; red "1 write · can’t commit" when PostgreSQL aborted it), and, the whole time it is open, "rolls back in 4:12" with "Keep open 5 min" (rose in the last minute). Keep running reads and writes, then type `COMMIT;` or `ROLLBACK;`.
- **Autocommit at the prompt (13 Dec, the user's call, canvas proposal B).** The terminal prompt's line ends with an Autocommit checkbox (off Production and read-only connections): ticked means Confirm commits is off. It saves the connection's setting and applies from the next statement, without a reconnect. A transaction already open still waits for Commit or Roll back; BEGIN still opens one that is yours to end. It replaced "Always allow my commits" (Commit bar button, strip chip, auto-commit line); since 16 Dec that choice is gone from the SQL editor too, and Edit connection no longer has a Confirm commits field: the Autocommit tick is the only setting.
- **The side line spans the transaction (13 Dec).** Every block from the BEGIN to the COMMIT or ROLLBACK that ends it carries the bar, reads included, in the transaction's tone (ochre, rose once rolled back, red when aborted); only writes carry the margin's state word and grey out when rolled back.
- **Preferences › Agents › Always allow** (since 16 Dec, one switch per agent in the Agents table): writes of every kind, on every connection, Production too. The agents' Commits column is gone, and so is Yours (your own Always allow was removed).

### Always allow an agent

Before 16 Dec, agent mode was per connection: Jnana asked the user to turn it on the first time an agent wanted a connection, and an Always allow box in that dialog skipped the question for one client (never on Production). **Agent mode is gone (board AN).** What is true now:
- **Who:** the client is matched by its name and program, as allowed clients are. Another program with the same name is not covered. It is asked once, on its first connect, in the crisp dialog ("Allow {agent} to use Jnana?", Esc is no, ↵ is yes); a no answers the agent `declined`, and until the user answers it hears `needs_user` with `needs: "allow_client"` (or `dialog_open` while another dialog is in front).
- **No gate on tools.** Every tool that runs SQL (`run`, `explain`, `batch`, `run_file`, `table_query`, `table_edit`, `export`) works on any connection once the client is allowed: reads run, writes ask on the card. `resume` no longer shows `agent_mode`; `list_tabs` doesn't either. The `agent_mode` value of `needs` is gone.
- **Every connect is told.** After the first Allow, each time an allowed client connects Jnana shows "{agent} connected": a toast while Jnana is in front, a macOS notification while it is behind. The connect right after the first Allow is not told twice.
- **Always allow writes** is a separate, later choice, made on a write card (Allow ▾, a click) or in **Preferences › Agents**, where each allowed client has an **Always allow writes** switch (with since when). It is Jnana-wide: every connection, Production included. Turning it off takes effect from the agent's next write. Remove deletes the client's entry altogether.
- **The user can still say no.** Deny on a card, Stop, Release, Disconnect in the status bar, and Preferences › Agents › Let agents connect remain. (The terminal header's Agent mode switch was removed on 13 Dec, the user's call.)
- **Activity:** no line for skipping a dialog any more (before 16 Dec: "{agent} is always allowed", with the reason "Agent mode turned on without asking"). Changing Always allow writes still shows as a Jnana line.
- It is stored as `always_allow` on the client's entry (`AllowedClient`, default false) in the agents preferences.

### What an agent may do on a connection (before 16 Dec: access by environment)

Until 16 Dec each connection had an access level set by its environment (No access, Read only, Ask before writes, Read and write; Production none, Staging and unset Ask before writes, Development and Local Read and write). They are gone: every connection is treated the same, as the 16 Dec section above says. What remains of them:
- **Read-only** is the connection's own Safety switch. The agent's terminal session is opened read-only, as for you. The server enforces it on PostgreSQL and MySQL; Jnana checks it on Oracle. `list_connections` says `access: "read_only"` there.
- **Ask before writes (issue #85)** is the rule everywhere, as `access: "ask_writes"`: reads run at once. Each write the agent runs waits in its terminal for the user's Allow or Deny (Esc), with no name typed, Production included. The agent hears `approved`, `declined` or `no_answer` (after 10 minutes).
  - **A write that wasn't run has a step of its own.** When the user chooses Don't run, or doesn't answer in 10 minutes, the answer's `step` names a step of that question, shown in the Agent page as "asked you to run …", with the outcome `declined` or `not run: no answer`. This holds for `declined` and `no_answer` only: an answer for a question that was cancelled (Stop, Release) keeps its own shape.
- **The run:** the write is tagged Ran in green and ends "Ran in X after your OK." (or "and committed."). Each answer stays as a line in the terminal. (There used to be a dry run block before it, dashed and grey with ↺; it was removed 19 Dec 2026. Old saved history that holds one loads as plain statements.)
- **Production (16 Dec):** no longer a step of its own. It was two steps, then one that needed the connection's name typed; now the card is the same Write card and nothing is typed.
- **Always allow runs a write without a question (Phase 19, 16 Dec).** The block still shows the Ran tag, "· without asking · Always allow".
- **Allow and Always allow (14q; every connection since 16 Dec):** the real-run card offers Allow (this write) and, in its ▾ menu, Always allow writes. Always allow covers this agent's writes on every connection since 16 Dec (Jnana-wide, Production too): INSERT, UPDATE, MERGE, DELETE, TRUNCATE, CREATE, ALTER, DROP, RENAME and code blocks (DO, PL/SQL, CALL/EXEC); before 16 Dec it was one grant per kind and per connection (edits, deletes, schema, its own commits), and those are dropped on update. Preferences › Agents lists each agent with its Always allow writes switch and when it was turned on (it was a Revoke button per row, before AC). It never covers GRANT and REVOKE, users, roles, session or system settings, or the other transaction control: those ask every time.
- **Jnana's own questions (before 16 Dec):** each had a switch in Preferences (an every-row UPDATE or MERGE, an every-row DELETE or TRUNCATE, DROP). They are removed: Jnana's questions never apply to an agent's statement. The write card, or Always allow writes, is the one decision. Your own statements keep them as Run anyway.
- **Told and shown:** the block says "Always allowed", Activity says "You chose Always allow Claude Code's writes on every connection" (and when it is taken back), and the answer says `by: "always_allow"` with `always_allowed`; the next answer after a change carries `always_allow_changed`.
- **The agent's COMMIT under Confirm commits** (before Phase 19, and not what happens since 16 Dec: an agent's COMMIT never asks, except one that would end a transaction holding your writes; the allowed write carries permission to commit it): unless its commits are always allowed, a COMMIT at the end of its input is not sent (`not_run`, `commit {status, message}`) and the transaction waits for the user's Commit bar (call `wait_transaction`); a COMMIT in the middle refuses the run. With commits allowed the tab commits itself after the run ("Committed automatically · Always allow for …", `commit.by: "always_allow"`).
- **Automatic rollbacks:** a transaction that Jnana or the server rolled back while open shows "Rolled back automatically · …" where the Commit bar was and in Activity, and the agent's next answer says `transaction_lost` (`ended_by: jnana`).
- **What the user sees before a write (phase 10; Phase 19 live QA, 13 Dec: no preview SELECT; the card asks only who, what kind and where):** the card names the agent, the write's kind and the connection. Outcome lines give counts ("Changed 4 rows in shop-pg and committed."). The tool results carry `rows_changed`. While a write waits, the Agent page lists it with Don't run / Run it (or "Type its name in the terminal" on Production), the status bar says "{agent} is waiting for your OK on {connection}", and Jnana asks for attention with a system notification. Edit connection had an Agents field to set one connection's level (not on Production; removed 16 Dec); see `docs/PHASE10.md`.
- **Your own gate (changed 16 Dec).** Your statements keep Jnana's questions (Run anyway), and an agent never answers them for you. An agent's statement does not meet them: the write card, or Always allow writes, decides. On Production an agent's write needs no typed name either; your own commits there always confirm (Production has no Autocommit tick).
- **Writes that wait for Commit** (before Phase 19; since 13 Dec a transaction the agent opened itself with BEGIN is its own to end, so it waits for no one): off Production, an approved or allowed write on a connection with Confirm commits on stayed in an open transaction for the user's Commit bar. `run` and `run_file` then answer with `transaction` (`open`, `writes`, `rows_changed`, `waits_for_user`, and a message), so the agent knows it isn't saved yet and waits rather than sending COMMIT itself. Without Confirm commits, the message tells it to COMMIT or ROLLBACK. When a run ends the transaction (COMMIT or ROLLBACK), `transaction` is `{open: false, ended: "committed" | "rolled_back"}`. With the transaction open, the answer also carries `next: "wait_transaction"` (see Waiting for the user). If the write's count is not known, `writes` is null and `uncounted` is true ("writes not counted").
- **Dry runs inside a transaction (14e): removed 19 Dec 2026.** Jnana no longer sends a `SAVEPOINT jnana_dry` or its undo; a write inside an open transaction is asked on the card like any other.

### What the user sees

- **The tab it works in comes to the front (the user's rule).** Every step that acts or reads in a tab brings that tab forward, a read included (`read_terminal`, `read_file`, `wait_transaction`, the catalog tools in a terminal), and the sidebar shows the Agent page of that connection, opening if it was hidden. Table details are left as they are. A read moves nothing while you are deciding (a card, a question, a dialog), and nothing moves at all while you type: it catches up on the agent's next step after a pause. `open_terminal` with `focus: false` still opens behind.
- **The tab it needs is opened (the user's rule).**
  - `run`, `ask_to_run` (with no terminal of yours in front), `explain` and `export` with no terminal of the agent's on the connection open one, as `open_terminal` does (the same checks, cards, keychain waits and reuse), in front; the answer carries `opened_terminal {terminal, handle, connection, adopted, message}`. `run` takes `connection`. With none named: the agent's latest terminal, else the only connection it works on in this session, else the only connected one, else `bad_args` naming the choices and nothing runs. A `terminal` that was named and is gone is still an error.
  - `read_file`, `edit_file`, `run_file` and the `table_*` tools on a file or table tab that was closed open it again when the call gives its handle, id, path or table; the answer carries `reopened`. `table_mark`, `table_edit`, `table_commit` and `table_rollback` then stop with `tab_changed` (the closed tab's rows and changes are not there): the agent reads and calls again.
  - Never a tab you closed while the call ran or waited (a batch or a code run is one call): that call answers as it would have; a later one may open it.
- **Your own panels.** In a table tab the sidebar shows Database with the table revealed and Table details opens; in a query tab the sidebar shows Scripts with the file revealed and Table details stay as they are; a terminal tab changes neither. A panel follows a change of who works or of which tab is worked in, not every click or step: a panel you pick or hide (⌘B, ⌘I, a rail button, Connections) stays until the tab in front changes or someone else starts to work there. An opening Jnana does by itself is never saved as your layout. At launch, with no connection open when you left (or a first start), the sidebar opens on Connections even if it was hidden; with one, the panels come back as you left them.
- **Each connection keeps its own panels.** A connection opened for the first time (or with nothing kept, or with "Reopen a connection's tabs" off) shows an empty query tab beside Database; Scripts comes once you act in it. Any other comes back as you left it (view, shown or hidden, Table details) when you switch to it, reopen it or start Jnana; the Agent page only where an agent works now. What comes back counts as your own choice on the tab in front: it moves only when the tab in front or who works there changes. The Connections panel is no connection's view: the last other one is kept (else Database), and picking a connection there takes you to it. An agent opening a connection shows its tab and the Agent page.
- **The agent’s tab.** Each agent works in its own terminal tab, named after it ("Claude Code · Terminal 2"), with a bot icon in the accent colour instead of the terminal icon.
  - A strip at the top says whose tab it is, with Stop statement while something runs.
  - Since phase 9 the terminal is shared: the user types at their own prompt in it too (see `docs/PHASE9.md`).
- **The reason.** Every input comes with the agent's reason, which is required. It is shown above the input in the tab, and in Activity next to the SQL.
- **Activity.** The agent's statements are tagged with its name. The list follows new entries from the bottom. **Open** on an entry (and ⌘K's recent queries) whose query no tab holds puts it into a new query tab, unrun; it never runs on ↵. There is no scratch tab: a call that names one (`scratch`, "shop scratch" or an old scratch file) is refused, saying that its text is now the script `scratch.sql` in the connection's Jnana folder.
- **Agent activity (Phase 20).** The Agent panel in the side panel (⌘⇧A, the palette's "Show agent activity", the status bar's agent pill, a block's step label, a query tab's step chip, a wait notification) lists what agents do on the connection in front, one row of at most two lines per step: who (the agent's mark, the You badge, or the step's number under its code run), what in plain words, the clock; then ◷ run time and the state word in the terminal margin's own icons and colours (✓ Committed, ○ Uncommitted, ↺ Rolled back, × Failed, ⊘ Not run, Cancelled or Refused, Waiting for you). It never shows SQL: a step says its query's name, else Jnana's generated name, else its kind ("Begin transaction", "Update on orders"); a file edit says "Changed 3 lines (2 added, 1 removed)". Writes keep their 3 px side bar. A code run is a quiet head ("Run c85 · 2 steps" and its state) with its numbered steps under it; a run of more than 10 steps folds to its last 5. Filters All, Needs you, Changes and Problems. Selecting a row (a click, ↑↓) opens its detail and moves nothing else: the reason, the outcome in words ("Updated 1 row in jnana_tt; you committed at 18:19", "Failed: column … does not exist. Nothing changed.", "You chose Deny at 16:20"), what the agent was told, and one "Show in Terminal N" (also ↵ or a double-click), which brings the terminal forward scrolled to the block; the block lights in the agent tint with a 1 px outline for 200 ms, fades over 800 ms and stays selected until you click or type (at once and steady under Reduce motion). A waiting step says "Answer in Terminal N": Allow and Deny stay on its card. Esc clears the selection; ←/→ change the filter. The header says the agent, its status (Working, Active, Waiting for you, Idle, Left, Released), what it holds with Release…, its live code run with Stop code run, and what is always allowed; ⋯ has Close finished agent terminals. The rows are kept across restarts (in `history.db`; Clear history removes them, and a deleted connection takes its own): after one they are listed above "Jnana restarted", and whatever was running or waiting says it ended with Jnana, never that it succeeded. An agent that comes back goes on in the same list, its step numbers continuing.
- **Wait notifications (Phase 20).** While Jnana is in the background, an agent that waits for you posts one macOS notification per waiting step: "RaviBot is waiting for your OK" (a write to Allow or Deny), "… is waiting for your Commit" (its `wait_transaction`, or a write held by your transaction); the old "… asks to turn on agent mode" went with Agent mode, and "{agent} connected" is told on every connect instead. It names the step, the connection and where to answer, makes no sound, and is withdrawn once answered or cancelled, or when the agent leaves. None while Jnana is in front. A click brings Jnana forward with the step selected, its terminal shown and its block lit. Preferences › Agents › "Notify me when an agent waits for me" (on by default).
- **Engine marks.** Engine icons are drawn in the engine's brand colour, per theme (tabs, sidebar, status bar, palette, Connections page, start view, New connection dialog). The colours are in `jnana_ui::engine_color`.
- **Refused writes.** A write on a read-only connection is not sent. The block says why; the agent can use `ask_to_run` so the user runs it themselves.
- **Status bar.** It shows "Claude Code connected" with a Disconnect button. While an agent waits for a Commit, it says "{agent} is waiting for your Commit on {connection}".
- **The Commit bar.** When the agent waits with `wait_transaction`, the Commit bar says "{agent} is waiting for your Commit or Roll back" (only "Roll back" once the transaction has failed). The Agent page says "{agent} is waiting for your Commit". The Commit bar shows only while an agent waits on your transaction: its `wait_transaction` (or you and it are both in it) (Confirm commits on or off; failed: Roll back only). Your own transaction alone never gets it, open or failed (the user's call, canvas P1, P3, P9, TX1): you type `COMMIT;` or `ROLLBACK;`. It sits under the transaction's last row, not the BEGIN that opened it. The status bar's "Transaction open" brings the terminal forward, scrolled to its prompt and focused. An open transaction with writes also counts in the close, disconnect, reconnect and quit guards; so does one on MySQL or MariaDB with no write counted, since whether it holds one isn't known. That includes one only the server's answer shows (`SET @x = f()` where f writes): it is the one's who ran the statement. Each write block of a transaction shows how it ended ("Saved · committed" or "Rolled back", by whom, automatically or not).
- **Writes not counted.** If Jnana knows a transaction has writes but not how many, the header, prompt marker, Commit bar, status bar, connections popover and ⌘K details say "writes not counted".
- **Not connected.** When an agent's socket drops, its terminal keeps the strip "Claude Code · not connected" for 15 minutes (see Sessions and resume). The strip shows Release while the agent holds the connection.
- **Release (14r).** Release is an icon button on the hold line (the strip and the Agent page), with a confirmation. It frees the connection for another agent. The agent's terminals and files there become the user's as they are, an open transaction stays open (now the user's, nothing rolls back), and a question or card of the agent that waits is cancelled. The agent is told: a call that was waiting answers `released` at once, and otherwise its next answer carries `released` (what became the user's, what was cancelled, and that it must ask for the connection again). Disconnect in the status bar still cuts the client off.
- **Agent status (14r).** One status for the Agent page header, the strips' chip and the status bar: Working (a step runs), Active (60 s after a step), Waiting for you (a question, card or Commit of its is open), Idle (60 s quiet), Left ("Frees at 15:17 unless it comes back"), Released. A step rail shows the last 5 minutes. The status bar also shows the user's own commits.
- **Agent page.** "Close finished agent terminals" closes the idle ones in one go; it shows only when there are such terminals.
- **Tabs come back (14l).** Closing a connection saves its tabs. Reopening it by any way (sidebar, ⌘K, ⌘N recent connections, an agent's `open_terminal`) brings them back, and so does launch. It covers every kind of tab:
  - files and untitled queries (kept as drafts);
  - table tabs, with their filters, sorts, limit and view;
  - terminals, with their blocks, title, last agent and open writes.

  A saved session that still has a Result history tab (the tab is gone since phase 23) restores without it; the other tabs come back as they were.

  An open transaction can't come back. The terminal says "Rolled back when the connection closed" or "when Jnana quit", with "(N writes)" if there were any. Production connections wait for their Connect click first. Turn this off in **Preferences › General › Reopen a connection's tabs** (untitled text and a terminal's unrun prompt are kept even then). **Close connection** always remembers the tabs; a call running when the user closes the connection is answered saying so. Deleting a connection forgets its tabs.
- **Agents' terminals after a restart.** They come back with the rest (14l) as the user's terminals, with their blocks and "Claude Code · not connected" until the agent resumes or adopts them (see Sessions and resume).
- **Activity while agents work (14m).** While a client is connected or a tool call runs, Jnana holds a macOS activity (App Nap off, "Agents are working in Jnana"), so a background Jnana keeps its speed. It lets the Mac sleep when idle. Nothing to set.

## How it works

```
agent ──stdio MCP──> jnana --mcp ──one Unix socket connection, JSON lines──> running Jnana (agent.sock)
```

### The bridge

`jnana --mcp` is in `crates/app/src/agents/bridge.rs`.
- It speaks MCP protocol `2025-06-18` and answers `initialize`, `ping`, `tools/list`, `tools/call`, `resources/list`, `resources/templates/list` and `resources/read`. Its capabilities are `tools` and `resources`.
- It keeps one connection to `<config dir>/agent.sock` for the session.
- On the first call it sends `{"hello": {"client": "<clientInfo.name>"}}`. The name is shown as a name: "claude-code" reads "Claude Code".
- If Jnana isn't running or agents are off, each tool call answers with how to turn them on, in the error shape below (`not_running`).
- While the user has the first-connection dialog open, the hello is answered with `needs_user` and the bridge passes that on (see Answers that need the user).
- If the link breaks (Jnana restarted), the next call reconnects and sends the agent's session token with the hello (see Sessions and resume). Only the read tools are retried once automatically (`list_connections`, `list_tabs`, `describe`, `search_objects`, `search_columns`, `relations`, `check`, `read_terminal`, `recent_runs`, `history_search`, `read_file`, `requests`); a statement is never sent twice. A failed call answers `disconnected` with the hint "call again to reconnect".

### The error shape

Every error is one shape, the JSON text of the MCP error result (`isError: true`):

```
{"code": "read_only", "message": "…", "hint": "…"}
```

`hint` is optional. `bad_args` names the argument in it (`argument: name`). A plain-text error from an older Jnana reads as `internal`. The codes (`agents/errors.rs`):

| Code | Means |
|---|---|
| `no_access` | The connection is hidden from agents, or the agent has no access |
| `read_only` | The connection is read only and the statement writes |
| `needs_user` | The user must act first (an approval card still waiting). Dialogs and settings come as a `needs_user` answer instead |
| `transaction_open` | A tool that can't run inside an open transaction (`close_terminal` while a statement runs or a transaction holds writes) |
| `no_terminal` | No terminal open, or the handle is unknown (hint: "see list_tabs for your terminals (t1, t2…)") |
| `not_yours` | Someone else's terminal or file where the agent's own is needed |
| `bad_args` | A missing or wrong argument, or a name that matches two connections (the hint lists the ids) |
| `names_extra` | More names than statements |
| `declined` | The user said no (Don't run, Not now, Deny) |
| `timeout` | A run or a wait passed its time |
| `disconnected` | The connection, the link or the agent's session is gone; the hint says what to do |
| `jnana_gone` | Jnana's window or the app is gone |
| `internal` | A Jnana fault |
| `connection_busy` | Another agent holds the connection (see One agent per connection); the message names the holder by its registered name |
| `needs_name` | The session has not registered a name; any tool but `register`, `resume` and the catalog resources answers it (see Agent names) |
| `name_taken` | `register` with a name another live session has, or one that left and can still resume (the message says when it left and until when it can resume, with `extra.left_at` and `extra.resumable_until`); `extra.suggestion` is a free one (such as `Orders2Bot`) |
| `too_many_terminals` | The cap of terminals on that connection is reached (see Terminals) |
| `no_session` | `resume` with a token that expired or belongs to another client |
| `busy` | The agent's own terminal or file is still running |
| `db_error` | The database refused a statement or a catalog read. The message is the database's own line (such as "ORA-03405: …"), not the client's wrapper ("ERROR at line N:") |
| `no_file` | No file open, or the file handle is unknown |
| `user_prompt_open` | One of Jnana's questions is open and waits for the user (see Blocking confirmations); the answer has `prompt`, `request` and `next` |
| `unsaved_changes` | A file has changes the user hasn't saved (`delete_file`), or the user's values or typing stand in the way (`table_edit`, `table_query`) |
| `tab_changed` | The table tab changed since the agent looked; nothing was run (`tab_state`, `changed_since`) |
| `transaction_lost` | The agent's uncommitted writes in this tab were rolled back by something other than its own ROLLBACK (the idle limit, the server, a lost session, the user's Roll back). Its next write or COMMIT there is not sent, once: `status: "not_run"`, `not_run`, `transaction_lost`. Reads go through and say it; after the refusal things go as usual. If the tab was closed meanwhile, the next write on that connection is the one refused. The session itself holds a write or COMMIT to that transaction as it takes it, so a Roll back under way at that moment refuses it too |

`bad_args` also covers a name that breaks the naming rule, and a second `register` with another name.

Outcomes are not errors. A refused write is a block whose `error` has `code: "refused"` (or `"error"`), and each step of a `batch` that failed holds an error object in the same shape.

### The service

The service is in `crates/app/src/agents/mod.rs`. It is started with the window and follows the preference.
- When on, it binds `agent.sock` with mode 0600. When turned off, it removes the socket and disconnects every client.
- It reads the peer's process id from the socket (`SO_PEERCRED` on Linux, `LOCAL_PEERPID` on macOS). If the peer is this Jnana binary (the bridge), the program is its parent; that path is what the dialog and Preferences show (`agents/peer.rs`).
- A client is allowed when its name *and* path match one the user allowed.

### Tools

**Tools offered (Phase 17, code mode).** `tools/list` holds seven tools: `codemode`, `register`, `list_connections`, `describe`, `wait`, `stop` and `resume` (`agents/code/mod.rs`, `OFFERED`). Every other tool below is a function of `jnana` inside `codemode` code, with the same name, arguments and answer. There is no way back to the full list. `wait` and `stop` also take `run` (a code run, `c3`). The tables below describe the tools themselves; they are the `jnana.*` functions.

The tools are in `agents/tools.rs`:

| Tool | Does |
|---|---|
| `list_connections` | The connections the agent may use: name, id, engine, database, environment, access (`ask_writes`, or `read_only` where the connection is read only; the same on Production), status |
| `open_terminal` | Opens a terminal tab for the agent on a connection, in front, and waits for its session. If the terminal's connection was lost it reconnects and waits; `connected` is true only when the session is ready |
| `run` | `sql` and `reason` are required. Shows the input in the prompt for a moment, runs it as a block that carries the reason, waits (default 120 s), and returns the new blocks. Says when the user is asked to confirm |
| `read_terminal` | The blocks of one of the agent's terminals (after `since_block`) |
| `stop` | Cancels what the agent's terminal runs, and says what it stopped (see Run answers) |
| `recent_runs` | The latest runs Jnana recorded on connections the agent may use, newest first: when, connection, SQL, outcome (run records only: since phase 23 Jnana keeps no result sets, and there is no Result history tab to relate them to) |

Phase 9 adds `batch`, `list_tabs`, `ask_to_run`, `annotate`, `history_search` and `bring_to_front` (`agents/collab_tools.rs`; contracts in `docs/PHASE9.md`). Phase 14 adds the tools below (contracts in `docs/PHASE14.md`):

| Tool | Does |
|---|---|
| `wait_transaction` | Waits for the user to Commit or Roll back (see Waiting for the user) |
| `reconnect` | Opens a terminal's or a connection's own connection again when it isn't connected; `why` required (see Reconnecting) |
| `wait`, `requests` | Collect or list async requests (see Answers that need the user) |
| `resume` | Takes an earlier agent session back (see Sessions and resume) |
| `check` | Says what each statement would need, without running anything |
| `search_columns`, `relations` | Find columns by name and type; follow foreign keys |
| `close_terminal` | Closes one of the agent's terminals |
| `rename_terminal` | Names one of the agent's terminals |

`describe` takes `objects` (up to 20) as well as `object`, and the catalog tools are described under Catalog tools.

`ask_user` is gone (Phase 17, 17-0): agents ask their questions in their own client, not in Jnana. Since 16 Dec Jnana's own confirms apply to the user alone: an agent's write meets the write card (Allow, Deny, Always allow writes), its commit follows the 16 Dec rules, and the user's Run anyway, Commit and Roll back stay theirs. `ask_to_run` is only for when the agent wants the user to run a statement (one Run, the user's run), and `annotate` stays.

`ask_to_run` never answers `waiting`. When its wait ends unanswered (5 minutes by default, or `wait_ms`), the request leaves the user's prompt and the agent hears `not_run` with `no_answer`; Activity says the real wait for that line. Calling it again with the same SQL while the ask is still open waits on the same ask. With `async: true` it answers a request at once, and `wait { request }` collects the outcome.

The agent can only use terminals it opened, or adopted (see Terminals).

### Run answers

What `run` and `read_terminal` send back, beyond the basics:
- **Rows.** A block that brought rows has `columns`, `types`, `rows` (objects by column; a repeated name becomes `name_2`), `row_count` and `rows_truncated` (with `rows_note`), besides `output`; so has each statement of `run_file`, whose `row_count` replaces the old `rows` count. A column is numbers or booleans only when every value is exact as one, else strings; NULL is `null`. At most 1,000 rows or 1 MB a result, and 2 MB an answer of several blocks (newest first). Stand-ins and long binary values (geometry and vectors too) stay as agents are told them (`values_not_shown`). Only this session's own runs are typed: what the user or another session ran (another agent of the same program too) reads as text, as before. A resumed session keeps its blocks; which session ran a block is not kept over a restart of Jnana, and it then reads as text. The Agent log keeps `row_count` and "N rows given to the code" in place of the rows, and a `wait` called directly leaves them out. In code, a row also answers to its column's name in small letters (Oracle's are capitals).
- **Database errors.** An answer from a database error has `code: "db_error"`, and gains `sqlstate`, `db_code`, `detail` and `db_hint`, each only when the database gave it.
- **`transaction`.**
  - `aborted: true` (PostgreSQL, after an error inside a transaction) means only ROLLBACK works; a COMMIT would roll back. `wait_transaction`'s `still_open` carries it too.
  - `ended` (`"committed"` or `"rolled_back"`) is left out when nothing ended. It is never guessed from the SQL text.
- **A COMMIT or ROLLBACK with nothing open.** Every tab has its own session, so it can't end what another tab holds. `run` and `run_file` say nothing was open there (`status: "nothing_to_commit"` or `"nothing_to_roll_back"` when the call was nothing else, or a write of yours waits in another tab), with `uncommitted_elsewhere` (the terminal or file by handle, and what to `call`) and `next`. `wait_transaction`'s `no_transaction` names them too.
- **The file and the user.** `run_file` and `edit_file` add `changed_by_user` (`from_line`, `was`, `now`) when the user changed the file since the agent last saw it. `run_file` adds `lines_moved` when its `-- jnana:` lines moved the lines below, and `open_file` says in `message` when `text` was not written because the file exists.
- **An Allow is only for what its card showed.** When a file's statements differ, as they come to be sent, from those the card was raised for, nothing (more) is sent: `status: "not_run"` (`"cancelled"` when an earlier part had already run) with `changed_under_card` and `not_run`, and the file's tab says why. An Always allow chosen on that card stands. A `delete_file` card deletes nothing when the file was moved, renamed or edited while it waited.
- **A held code step.** While the user is deciding (a question of theirs, a card, Preferences), a code run's `paused` answer says `waits_for: "user_deciding"` and which, and that the step hasn't started.
- **`busy`.** While one of Jnana's questions is waiting for the user, `run` refuses with code `busy` and the hint "call again once the user has answered".
- **Long output.** A block's `output_note` says what was cut and how to get the rest (LIMIT or OFFSET). A long result keeps its footer. Values over 500 characters are cut and marked "…(N chars)".
- **`dry_run` is gone (19 Dec 2026).** The tool and a `dry_run` argument on any tool answer `bad_args`: "dry_run no longer exists in Jnana; run the write, and the user decides on the approval card (check says what a write needs). Nothing was run." In code mode, `jnana.dry_run(...)` throws the same message as a `JnanaError`.
  - A PL/SQL block still ends with its `/` line (never `/;`) when Jnana ends it with a COMMIT.
- **`position`.** A database error answer carries `error.position: {line, column}` when the database gave one (PostgreSQL). Jnana hides PostgreSQL's raw `POSITION` line in the error text.
- **A missing terminator.** An agent's input is whole by definition: where the last statement of `run` or `ask_to_run` only lacks its terminator, Jnana adds the engine's own (`;`, or the MySQL `delimiter`), sends it, and the answer says `terminator_added: true`. The card, the block and History show the statement as sent. It adds none where a cut-off text could do too much (a DELETE or UPDATE with no WHERE, TRUNCATE, and what can't be rolled back, such as DDL on MySQL and Oracle): that stays `incomplete`, saying to end it with `;` and why. A comment after the last statement is nothing to end.
- **`status: "incomplete"`.** Input that ends inside a quote, comment, bracket or dollar quote, or a PL/SQL block with no line holding only `/`, does not run its last statement. The answer says `status: "incomplete"` with `error.code: "incomplete"`, naming what is open.
- **`by: "always_allow"`.** When a write ran under the user's Always allow, the answer says so, with `always_allowed` (the kind and when the user chose it). A plain Run it approves that one write only. (`access_changed` is no longer set by a card's Always allow. It comes on the agent's next answer when the user changes its access on a connection it works on, in Edit connection or Preferences, and Activity says so too.)
- **Transactions that can't be saved.** When a transaction is aborted, `transaction` also says `writes_lost: true` and `next: "ROLLBACK"`; the counts stay but nothing in it can be saved.
- **Read-only transactions need no user.** A transaction with no writes (BEGIN; SELECT …) answers `waits_for_user: false` and `next: "ROLLBACK"`. The agent ends it itself, whatever Confirm commits says.
- **Running and cancelled.** A block still running carries `elapsed_ms` (the time so far) and what to do next. A cancelled block's `error` has `cancelled_by`: `"agent"` if the agent stopped it, otherwise `"user"`. A statement a code run's end cancelled says who ended the run, in the run's `by` words: `"user"`, `"agent"` (its `stop`, its leaving, or an error in its code), `"limit"` or `"jnana"`.
- **`stop`** answers `stopped` (true or false). When it stopped a run it also gives that run's `block`, `status`, `elapsed_ms`, and the error with `cancelled_by`. `wait` on a stopped run returns its final answer; a collected request that still runs says `still_running: true` (not `timed_out`). Every write answer carries `transaction`.
- **A stopped statement is never sent afterwards.** `stop`, `stop { run }`, Esc or Stop by the user, closing the tab and the agent leaving also reach a statement that was allowed and not yet sent: it is kept back, its block reads "Not run · stopped", and its call answers `status: "cancelled"` with a `message` starting "Not sent" (a `run_file` lists what was never sent in `not_run`). The check is the last thing before the tab runs it, and a run already handed to the database refuses to send after a stop. A statement that had been sent is cancelled on the server and told as it went: `stop` says `stopped: false` with `rows_changed` when it had already run, and `stop { run }` lists `handed_over` `[{terminal, block, outcome, rows_changed}]` (`ran`, `cancelled by the server`, `failed`, `not sent`, `not known yet` or `not known`), with the `transaction` left open. A statement the server had already run reads as run everywhere (its block says so, never "Cancelled."), and `stop` adds that nothing more is sent, what of the input was not (`not_run`, also on the `run` answer) and how to end an open transaction. An outcome nobody knows is an error that says so, never "cancelled". `stop` is never held while the user decides, so it can end the card being decided.
- **Who stopped a statement (phase 23).** Every statement a stop cancelled records who did it, and Activity says it in the row's words and in its export (below). The agent is recorded by the name it registered, never by the MCP client's own name (`CancelledBy::Agent`; the user is `User`; Jnana on nobody's request, for example when the app quits or a limit is reached, is `Jnana`). So `stop`, and `close_terminal` on a terminal that is still running, answer `needs_name` and stop or close nothing when the session has not registered: an unnamed stop would put a false name in the user's Activity. Ending a code run (the user's Stop, the agent's `stop` or leaving, a limit) now stops the run's statements in its file tabs as well as in its terminals, each recorded with whoever ended the run; a statement the user started in the same file tab carries on, and is not the run's to stop.
- **What was sent.** Where Jnana rewrites a statement before sending it (Oracle's LIMIT as FETCH FIRST, a terminal's bind-variable block), the result keeps the SQL actually sent (`StatementResult.sent`), and the block's output says "Ran as …" (`ran_as`).
- **What the card covered.** One approval card covers the writes up to the statement Jnana questions: `card_covered` lists them, `kinds` gives their kinds, and an approval says `by: "user_on_card"`. `names_written` and `names_not_run` say which names ran and which didn't. Whether earlier writes should run before a questioned statement is still open.
- **The answer's honesty.**
  - A write that is not committed says so.
  - When `read_write` ran a schema change without asking, the answer says so.
  - A statement with no known verb, and transaction control (BEGIN, ROLLBACK), get no write card. ROLLBACK reports what it undid, and a COMMIT with nothing open says so.
- **Who sent the COMMIT.** When Jnana commits automatically under the agent's Always allow, the block says so: `sent_by` (and `by: "jnana"`), and `transaction_end` is the outcome line every block of the ended transaction carries. Every ended transaction says why and by whom (`ended_by`), `rollback` reasons name the limit, and `{open: false}` is what no open transaction looks like everywhere.
- **Oracle.**
  - `::` is not a bind. An unbound bind variable fails at once with ORA-01008.
  - A timestamp shows the column's precision (FF by default).
  - Oracle treats '' as NULL, so `check` adds a note on a write that sets '' ("this sets NULL, not an empty string").

### State on every answer

- **`connection_state` and `transaction`.** Every answer (or refusal) of `run`, `ask_to_run`, `read_terminal`, `stop`, `run_file`, `open_table`, `table_*` and `reconnect` for a terminal carries `connection_state` `{name, state, why?, read_only, waiting_for_free_connection?}` and `transaction`. `state` is `connected`, `connecting`, `lost`, `failed` (`why`), `not_connected` or `waiting_for_keychain`. `transaction` is always there: `{open: false}` when none; `{open: null, message}` while a statement still runs and none is known; on a lost session `{open: false, note}` (the server rolls back what wasn't committed; a COMMIT in flight may or may not have taken effect).
- **`app_state`.** The first answer of a connected session (so also the first after a reconnect or a `resume`) lists the connections that are open, held or have a tab, with state and open transactions (and whose), how many other connections there are, the agent's terminals and files, and what waits for the user (`waiting_for_user`).
- **`now`.** Every answer that reaches the agent (a direct tool, a refusal, a code run's answer, `wait`) carries where things stand, read as it leaves: `connections` (`name`, `engine`, `state`, `access`: `ask_writes`, `always_allow` or `read_only`; `read_only`, `production` when so), `tabs` (`handle`, `title`, `kind`, `running`; at most 6, then `more_tabs`) and `worked_in`, `transactions` (`"none"`, or each `where`, `by`, `writes`, `rows`, `next`) and `waits_for_user`. Only the tabs the session works in: its own and those it has named in a call. On the first answer `app_state` lists the connections and tabs, so `now` says `connections_and_tabs: "in app_state"` for them.
- **`since_last_call`.** What happened since the session's previous answer, oldest first, each `{at, by?, what, where}`, in passive words: a transaction committed or rolled back, a tab closed, reopened (recognised by its file or table) or renamed, its file edited, its table's filter changed or a key followed, a card or question allowed, denied or closed unanswered, a run stopped, a connection lost, connected or disconnected, read-only or Always allow switched, another agent taking the connection. `by` (`user`, `agent`, `jnana` or `server`) is there only when a source knows: what was written down where it was done (`connections/src/acts.rs`), the canceller in Activity, how the session ended, the transaction's ender, the other agent's hold. Never a guess. Every session that can still resume is followed. What a call does itself isn't repeated; what others do during it is. Nothing: left out. At most 15, the rest counted in `earlier_not_listed`. A code run's steps hear only what happened in their own tab during the run; the run's answer has it all.
- **Nothing waits on a connection that can't run.** A lost or connecting one answers `not_connected` or `reconnecting` with `not_run`. For a file or table tab "lost" means all of it: one tab's lost session among live ones stops nothing (the tab's run opens a session, as the user's press does), and a connection lost altogether is reconnected first by `run_file` and `open_table`, as `run` does for its terminal (never one whose Reconnect is Manual); the user's lost terminals that come back with it say so. A refused sign-in is remembered: no later call tries the old password again until the user connects it or changes the password. So does a closed or failed terminal. **An agent's call connects what isn't connected, Production too** (the user, 23 Dec): `run`, `open_terminal`, `reconnect`, `run_file`, `open_table` and `table_*`, on an idle or failed connection and on a restored tab or terminal waiting for Connect, in plain sight (strip or status bar, Activity, who and why). Jnana still never connects Production by itself at startup or restore, a connect changes nothing about writes (they still need the card), and it never goes past the user: a password to give answers `needs: "password"`, a refused password isn't retried, a keychain prompt is yours, and a terminal whose connect you stopped is not restarted by a run (`needs: "user_connect"`). `table_query` gives no rows unless its own query finished: `running`, or `failed` with the tab's words. A Review's `applied` is `committed: true`: Apply commits its one transaction.

### Names and handles

- **Names filled in (14c).** A statement's `name` is optional now. When the agent gives none, Jnana generates one and the answer says `named_by: "jnana"` (otherwise `"agent"`). More names than statements gives `names_extra`. Commands (SET, `\d`) take no name. Generated names are unique within one call: a repeat becomes "… (2)", "… (3)".
- **Handles (14g).** Terminals and files have short handles, `t1`, `f1`, numbered per agent session and never reused in it. They are accepted wherever a terminal or file is asked for, along with the numeric id and the title. Answers carry `handle`; the numeric `id` stays for one release. A handle is given when the agent opens, adopts or resumes a tab, or when it is first shown a tab of the user's (`list_tabs`). Handles are not saved across a Jnana restart; `resume` numbers the tabs again.
- **Connection names (14g).** `list_connections` flags `duplicate_name: true` when two connections share a name and `name_empty: true` when one has none (it then shows as `user@host/db`). Using a name that matches two connections gives `bad_args`, with the ids in the hint.
- **Merged connections (15c).** When the user merges two saved copies of one database (or Jnana does it for them at launch, with an Undo), the copy that goes is gone from `list_connections`: it lists the kept connection only. An agent that still holds the old id is not given an error. Every tool that takes a `connection` and is sent a merged-away id runs on the kept connection, and its answer carries `connection_merged {was, now, note}`: the old id, the kept id, and a note naming the kept connection and telling the agent to use that id from now on. There is no `hint` to retry; the call has already run. Refusals carry it too, and so does the first answer through a handle that moved with the merge. Sessions resolve old ids the same way (`sessions.json`, handles and holds move to the kept id; `resume` shows the kept one). A merge never happens while an agent has a request open on either copy, or while two different agents each hold one: it waits for a later pass. If the user Undoes the merge, both connections are listed again and the old id works as itself.

### Answers that need the user

When something only the user can do blocks a call, the tool answers instead of hanging:

```
{"status": "needs_user", "needs": "allow_client" | "dialog_open" | "user_deciding", "message": "…", "retry_after_ms": 3000}
```

| `needs` | Means |
|---|---|
| `allow_client` | The first-connection dialog is waiting for the user |
| `dialog_open` | Another dialog is in the way |
| `user_deciding` | The user is deciding something in Jnana (Preferences, any dialog, sheet or popover, or a prompt in a tab), and no agent action starts until they are done. The call waited (120 s, or its `wait_ms`) and nothing ran: the answer has `open` (what is open), `not_run` (what would have run) and `retry_after_ms`. This is the usual answer since 16 Dec; see "No agent action starts while you are deciding" |

The agent tells the user, waits `retry_after_ms` and calls again. `open_terminal` takes `wait_ms` to block for that time instead (default 0).

**Async requests.** The tools that can wait on the user (`ask_to_run`, `run`, `table_edit`, `wait_transaction`) take `async: true`. They answer at once with `{request: "r7", status: "pending"}`, and the agent carries on:
- `wait { request, wait_ms? }` waits for that request (default 30 s). A finished request is collected once. When it returns the request's final answer, it also carries `step` and `connection` (the connection id) of the step the request began, unless the tool's own answer already has them.
- The immediate answer (`{request, status: "pending"}`) can't name the step, because the run hasn't begun one yet. The Agent page keeps both answers on the step, in order: the pending one first, then the one `wait` collected.
- `requests {}` lists the open ones, with the tool and since when.
- Requests belong to the agent session, not the socket: they survive a dropped connection for the grace, and `resume` lists them. They go when the session expires, and are not saved across a Jnana restart.

### Waiting for the user

**`wait_transaction { terminal?, wait_ms?, reason, async? }`** (14a) waits while the transaction the agent left open waits for the user's Commit bar. `reason` is required; `wait_ms` defaults to 10 minutes. It answers:

| Answer | Means |
|---|---|
| `committed` | The user committed |
| `rolled_back` | The transaction was rolled back |
| `outcome_unknown` | The connection's session ended while the agent's COMMIT was running (`ended_by: jnana`), so it may or may not have committed |
| `still_open` | Time ran out; call `wait_transaction` again |
| `no_transaction` | None is open; `last` says how the last one ended |

Each answer carries `writes`, `rows_changed` and `ended_by` (`user`, `agent` or `jnana`). `outcome_unknown` (phase 23) is told as it is: its `why` is "the connection's session ended while its COMMIT ran" and its message says the COMMIT may or may not have committed, so the agent must not run its writes again and must check the data first (or ask the user). Jnana never tells the agent `transaction_lost` (rolled back) for it: that entry is for rollbacks Jnana really did, and a lost COMMIT is not known to be one. The user sees the same in Activity ("neither committed nor rolled back"). `still_open` also carries `aborted: true` when the transaction is aborted (see Run answers). A transaction that holds nothing to save (0 writes, or aborted by an error) is never a wait on the user: `wait_transaction` answers at once with `holds_nothing: true`, a `why` and `waits_for_user: false`, and `rollback: true` makes Jnana roll it back now, without a card, as a step of its own. `export` is allowed over such a transaction. After Release the user's transaction says nothing for the agent to do. `last` is truthful (times, `saved_since_last`). One `wait_transaction` is one step. The answers to `run` and `run_file` that leave a transaction open say `next: "wait_transaction"`. Never for a transaction in the user's own terminal: `wait_transaction` takes only your terminals, so neither the answer nor a refusal there names it. A `run_file` whose COMMIT is held for the user and that has nothing failed or stopped answers `status: "waits_for_user"`, never `done`; a `batch` stops there with `waits_for_user: true`. The held COMMIT's Activity line says how the transaction ended once it does, and a code run's count follows. `list_tabs` says a transaction in the user's terminal that holds only your writes (this session's) as your run answers do. The user's press takes the place of your run that waits for its connection, and `run_file` then says it didn't start; a run of theirs going or waiting in the file keeps your next part back. The Commit bar shows "{agent} is waiting for your Commit or Roll back" while the agent waits, so the user knows why it is there.

### Blocking confirmations (14o)

**Since 16 Dec Jnana's questions (Run anyway) never apply to an agent's statement,** so none of its runs stops at one: the write card, or Always allow writes, decides. `run_file` runs a file to its end, every statement answered, and `confirmation.answer` says `not_asked`. The rest of this section is what Run anyway, the card's Run it and (until 16 Dec) Production's typed name did before, and it still describes the user's own runs, where each blocks Jnana's window. The user decides them; an agent never applies them.
- **The run stops there (before 16 Dec; an agent's run no longer stops at Jnana's question).** `run` and `run_file` stopped at the statement Jnana asks about and answer `status: "needs_user"` with a `request`. `wait { request }` collects the answer.
- **What comes back.** `confirmation {statement, answer, by}` (`answer`: `none`, `cancel` (the user's Cancel or Esc; `by` says which), `run_anyway` or `not_asked`; `by`: who or what answered, for example `card` when the approval card's Run anyway answered Jnana's question, or `dialog`; a prompt that was left is never read as Run anyway), `not_run` (the statements after it, as typed, each with why it didn't run) and a `status`: `declined` (Esc), `no_answer`, or the statement's own outcome after Run anyway (`confirmed` or `failed`). `confirmation` and `not_run` carry the same fields on every path, `run_file` included (there each statement also has its step, `file_line` and `position`).
- **The rest never runs on its own.** Neither answer runs the `not_run` statements. Call `run` again to run them. The user's own typed scripts stop the same way, with the muted line "N statements after it not run."
- **`user_prompt_open` (no longer the main path, since 16 Dec).** A prompt in a tab now holds an agent's tool at its start and ends in `needs_user` with `needs: "user_deciding"` (see "No agent action starts while you are deciding"), not in a refusal; what follows is the older refusal and the request it carried. While a prompt is open, a tool that acts in the window is refused with `prompt {kind, where, statement, request}`, the `request` to collect and a `next` (`wait { "request": "r4" }`). The tools: `run`, `run_file`, `edit_file`, `open_file`, `save_file`, `release_file`, `table_read`, `table_query`, `table_edit`, `table_mark`, `table_review`, `export`, `explain`, `open_terminal`, `close_terminal`, `ask_to_run`, `annotate`, `bring_to_front`, `show_as` and `batch`. The request's own run is exempt. Reads that don't touch the window (`read_file`, `read_terminal`, `list_tabs`, `describe`, `wait`, `stop`, `requests`) still answer. A `batch` ends at a step that waits for the user.
- **Pending approvals end with their terminal.** An approval is cancelled when its terminal closes or stops, the agent is released or disconnects, and the terminal says why.
- **Calling the user, once.** On macOS Jnana bounces the dock icon once per pending request or approval and sends no system notification; on Linux it also sends a desktop notification (`notify-send`).

### Files and tables (14p)

- **`run_file`** runs a file's statements one by one. `statements` lists each with its name, status, `rows` or `rows_changed`, message, `elapsed_ms`, the first 50 rows as TSV, and `error` (sqlstate and position when the database gave them), plus Messages, naming and `transaction`. Since 16 Dec it runs to the end of the file: Jnana's questions don't apply to an agent's statement, so every statement is answered, and `confirmation.answer` is `not_asked` (before, it stopped at the first statement Jnana asked about, with `confirmation {statement, sql, answer}` and `not_run`). A write asks for Allow on the write card in the terminal it runs in, unless the agent has Always allow writes.
- **`run_file` says what was not run (phase 23).** When a run stops between or inside its parts, the answer's `not_run` lists what was never sent, each with `statement` (1-based), `sql` and a `why`; what ran is never in it. After a refusal or a failure partway it starts at the first statement of the part that stopped, and includes the parts after it that were never sent. Each entry says whose stop it was: "Jnana refused this statement (see error and the messages array in this answer), so nothing of it reached the server" for the refused one, "an earlier statement was refused" for those after a refusal, and "an earlier statement failed" for those after a failure. When `wait_ms` ends while a statement is still going, nothing failed: the answer's `status` is `running` (and `running: true`), the statement in progress is listed in `statements` with `status: "running"`, and the statements after it are in `not_run` as "not sent: the run was still going when wait_ms ended (call run_file again with statement: N)". The file tab's Activity lists the same statements in the same order, so the user and the agent are told the same. The answer's `messages` is what Jnana said about the run (a refusal, a connect that failed, a notice the server sent); it is no longer shown to the user as a Messages tab, the user reads the same words in the tab's Activity, under the run or as one of the tab's own rows.
- **What the file tab shows.** The user's own file run waits at a question and goes on with the rest once they answer Run, asking again at the next statement that needs it (since 24 Dec; an agent's file run hasn't been asked since 16 Dec). When they cancel, it says "Statement N wasn't run" and that the statements after it weren't either, in the tab's Activity (since phase 23 the query tab has no Messages tab: its words are rows under the run, or the tab's own "Not sent" and "Not run" rows, which are never written to the statement log because nothing was sent). An answer the user gave to the same question earlier isn't asked twice. A run's row and a statement's receipt carry what the server said while it ran: notices, warnings and, on Oracle, DBMS_OUTPUT lines. Oracle query and file tabs turn DBMS_OUTPUT on themselves when they open and on reconnect (`DBMS_OUTPUT.ENABLE(NULL)`, shown in Activity as Internal), unless the user turned it off with `DBMS_OUTPUT.DISABLE`; after each statement except a top-level SELECT or WITH, Activity also shows one Internal line, `-- read DBMS_OUTPUT`.
- **Around it.** `check { file }` says what a file's statements need. `wait_transaction { file }` follows the file's transaction. `release_file` gives the tab back to the user (below). `list_tabs` says each tab's `kind`, and for a file its `transaction` (as `run_file` answers it; `{open: false}` when none).
- **Reading and editing a file.** Every `read_file` answer has the text's `version`. `since_version` (default: since the agent's last read or edit) makes `changed_since` say whether the text moved, and `user_typing` is true while the user's cursor is in the editor and the text moved since the agent last saw it. `edit_file` takes `expect_version` and is refused (`bad_args`) if the text changed since, so the agent reads again. Its answer gives the new `version`, `written` (what is there now), `added` (its lines) and `name_lines_added` (the `-- jnana:` lines among them), and `names` has one result per name. The text is kept as sent: a statement that shares a line with the one before gets no name line. `edit_file` also refuses an insert under an unterminated statement. Since Phase 17 its answer also says `start_line` (where the new text begins) and `replaced` (the text of the lines it replaced, empty for an insert), so the Agent page can show the change as a diff.
- **`open_file` with no path** (17l) opens a new untitled query tab on the agent's connection (`connection` if it has no terminal), as ⌘T does, held by the agent: "Query 3", never a file on disk. It needs only `reason`; `text` or `name` without a `path` is refused (`bad_args`: the tab opens empty, so give `path`, or `edit_file` after). No gate: nothing is read or written. The answer is `open_file`'s usual one with `path: null`, `title`, `lines: 0`, `created: false` and a `step`. `save_file` later needs a path.
- **`open_table { table, connection?, reason }`** opens that table's tab (`schema.name`, or `name`), in front. A bare `name` is looked up in this order:
  - the connection's current schema;
  - the profile's default schema;
  - a single table of that name anywhere.
  
  If none of these settles it, the answer is `bad_args` with `schemas_tried`, and `schemas` lists the schemas that have a table of that name. The tab opens as the sidebar does, held by the agent; an open one is reused. A reused tab that had followed a foreign key returns to its own table, and `message` says so; where leaving the other table would ask the user something (open changes, a cell being typed into), the table gets another tab, which `message` says too. `table_query`, `table_read` and `table_mark` then work in it. Needs access to the connection (No access refuses with `no_access`). Answer: `{step, handle, file, table, rows, truncated, columns}` (`rows` is how many are shown, `truncated` is true when there are more); if the rows haven't shown yet, `rows` is null with a `message`.
- **`delete_file { file | path, reason, wait_ms? }`** asks the user to delete a file they keep. It asks like a write: a card in the file's tab (opened to ask when it isn't open) with Don't delete and Delete (no focus and no key until you put the keyboard on the card; then Esc is Don't delete), and Always allow never covers it. Delete moves the file to the system Trash. The call (or the code run's step) waits as for a write (`wait_ms`, default 120,000). Answer `{step, status, path}`: `deleted`, `declined`, `no_answer` (nobody answered, or the card was taken back when the agent stopped, left or was released) or `failed` (with `error`: the move to the Trash failed and the file is where it was). It is refused, and nothing is asked, with `unsaved_changes` (the file has unsaved changes), `no_file` (it doesn't exist) or `busy` (the tab already has a question open).
- **`move_file { file | path, folder, connection?, reason }` and `rename_file { file | path, new_name, connection?, reason }`** (phase 23) do what the user's Move to… and Rename in Scripts do, so everything the user can do with a query file an agent can do too. `file` is an id, handle (`f1`), path or title of an open file tab; `path` is a file in the connection's Jnana folder (`reports/old_totals.sql`), used instead of `file`, with `connection` (name or id; default the agent's terminal's). `folder` is relative to the Jnana folder (`reports/daily`, `""` for the Jnana folder itself) and a folder that doesn't exist yet is made, as the picker's New folder… does. `new_name` is a plain file name; `.sql` is added when it has no extension. The file shows in its tab, in front (opened to show the change when it isn't open), the change is a numbered step in the Agent panel (a query tab's own Activity lists SQL runs only, never file operations or code runs; `run_file`'s statements are runs, so they show there, by the agent's name), and its open tabs and a resumable session's path follow it. Answer `{step, status, from, to, path, handle, file}`: `status` is `moved` or `renamed`, `from` and `to` are relative to the Jnana folder, and `created_folder: true` is added when the target folder had to be made. Refused, with nothing changed (a refused change that got as far as a step says so in its outcome, "not moved: …" or "not renamed: …"):
  - `bad_args`: a file outside the connection's Jnana folder (the user can move it from Scripts); a table tab's script (it stays where its table's tab finds it); for `move_file`, a `folder` that isn't inside the Jnana folder, the folder the file is already in, or a file of that name already there; for `rename_file`, a `new_name` with a slash, the file's own name, or a name already taken in that folder (a change of case alone is allowed); a missing `folder` or `new_name`.
  - `not_yours`: another agent is working in the file; the message names it by its registered name and says it can be moved or renamed once it releases the file.
  - `busy`: the file is running in a tab; wait for it or stop it.
  - `no_file`: `path` doesn't exist, or the tab has no file on disk yet (`save_file` it with a path first).
  - While a prompt or overlay is open in the window, both are held like every acting tool (see "No agent action starts while you are deciding").
- **`release_file { file, reason? }` is a step, never silent** (phase 23; before, an agent let go of the user's file and nothing said so). It gives a file tab the agent opened or adopted back to the user: the release is a numbered step titled "Released {file}" with the outcome "released", in the Agent panel (not in the tab's SQL Activity), and the answer is `{step, released, file, opened_by: "the user", edits_kept: true}`. The tab says "{registered name} released this file at HH:MM. Its edits stay; undo them with ⌘Z." and the agent no longer edits or runs it. A running file is refused with `busy`. A tab whose connection is gone has no Activity to log in, so the answer then has no `step`, and it is released all the same.
- **`explain` and `export` on a file statement.** Both take `file` + `statement` (1-based) instead of `sql`. `explain` plans it in the agent's terminal and notes that the file's open transaction isn't seen there. `export` is refused with `transaction_open` while the file's transaction is open, for the same reason. Its answer is `{status, exported_rows, path, bytes, block}`, where `status` is `done`, `empty` (0 rows, with a warning), `failed` or `running`.
- **`check` on Oracle.** A statement with LIMIT gets a note: Jnana runs it as FETCH FIRST n ROWS ONLY (with OFFSET m ROWS when there is an offset), and the block says `ran_as`.
- **`describe`.** A column's `default` is JSON `null` for a NULL default, and the key is left out when there is none.
- **Query-tab confirmations.** A file or query tab's question is read through the tab's own `confirming()` and `confirm_answer`, not by parsing text, so the agent's `confirmation` and `not_run` match what the user saw.
- **`table_query`** keeps uncommitted changes, anyone's: each follows its row by primary key, so row numbers may move (a call by number made before is then `tab_changed`; by key it goes through). A changed row the query no longer returns stays uncommitted: `in_results: false`, with its `key` and no `row`; `undo` still takes your own back by id. With an edit's statement on its way it waits for that first, answering `running` if it is still waiting; `not_run` when something in the tab waits for the user. While the user is typing in a cell it waits for them to leave it.
- **A table tab has no SQL editor (phase 22).** Editing its text is refused with "A table tab has no SQL editor: its query is the table query bar's. Open a query tab to write SQL."; use `table_query` for the table query, or a query tab for your own SQL. Every run an agent makes in a table tab (`table_query`, paging, Load all and its count) is tagged with that tab and appears, as the agent's, in the tab's own Activity (the toggle at the end of its paging line) as well as in the global one.
- **`table_read`** shows the SQL, the user's uncommitted changes, each column's type, the keys and NOT NULL flags and the paging fields (`returned`, `shown`, `more_in_tab`, `next_offset`, `limit_reached`, `more_on_server`) and `tab_state`. Cell values are all text (`"3"`, `"true"`) or null. `more_on_server` comes from what the tab knows (false once Load all has fetched everything). Each of `uncommitted_changes` is one change: `kind`, `row`, `column`, `old`, `new`, `by` (`you`, `user` or another agent's name) and `state`: `ran` (in the open transaction, not committed), `running`, or `not_run` (kept, in no transaction).
- **`table_edit { file, cells?, add?, delete?, undo?, reason, wait_ms?, expect_version? }`** changes cells, adds rows (`{column: value}`; a column left out takes its default) and deletes rows, all of one call or none, under the terminal's rules: one write card in the tab for the whole call (Deny, Allow, Always allow writes) unless Always allow already covers it (the answer then says `by: "always_allow"`), then one action at once in the tab's transaction. A row is named by `row`, `key` or, for one added here, `new3`. `undo` (alone in the call, no card) takes back the agent's own changes by id (`"c3"`): one not run is dropped, one that ran is rolled back to its savepoint and what was made after it runs again; the answer's `undid` lists what went. Refused once the user has changes of their own in the transaction (their Undo makes it theirs too: the agent then can't commit it either), when someone else built on the change, or while the user is typing. A new row's `key` is null when the server didn't say it, and that row can't be changed again. The answer is `ran` (each change's `before` and the server's `after`), `declined`, `no_answer`, `cancelled` (stopped while its card waited: nobody answered it), `not_run`, or `failed` with everything in the transaction rolled back (`undone`). While the user's changes are uncommitted the write waits, with no card. Refused, with nothing run: the user's own value, the cell or row they are typing in, or while they have changes kept (`unsaved_changes`); a read-only connection; a table with no primary key; a row past the end or a key not shown; NULL in a NOT NULL column; a value the column can't take; a computed column; an added row lacking a required value; a row both changed and deleted; an unknown column; a tab that changed since you looked (`tab_changed`). `stop` cancels it, and so does the user's **Stop** on the tab's strip or on the step in Activity, whatever it waits for; the answer says the user chose Stop. A statement already running beside the user's own changes is cancelled only by the user's Stop (it rolls everything back, keeping every value), never by the agent's `stop`. One held write at a time: a second `table_edit` while one waits for the user is `not_run`. A `failed` answer's `failed` says the server's words (`error`), why, and, when the server named it, the change (`id`, `kind`, `row`, `key`, `column`, `value`). `transaction` (`open`, `status`, `changes` by author, `waits_for_user`, `next`, `since`, `rollback_in_s`) is in every answer about the tab, and each entry of `uncommitted_changes` has its `id`.
- **`table_commit` and `table_rollback { file, reason }`** end the agent's own transaction, with no card. All changes its own: `committed`, `rolled_back`, `commit_failed` (rolled back) or `unknown`. Otherwise not run, `waits_for_user: true`, `next: "wait_transaction"`; `wait_transaction { file }` accepts a table tab. An agent that leaves leaves its transaction open for the user; leaving never commits. `table_review` no longer exists: a call says so and runs nothing. `wait_transaction` on a table tab answers `committed`, `rolled_back`, `unknown` (the COMMIT's answer was lost: check the data), `pending`, or `no_transaction` when nothing is uncommitted there and nothing has ended, and `table_read`, `table_query` and `wait_transaction` carry `last_end` (`end`, `by`, `cause` when Jnana ended it, `at`, `rows`).
- **`tab_state`** is in every answer about a table tab and on each table tab in `list_tabs`: `state_version`, `table` (the table on show, which rows and keys are of), `trail` and `trail_at` (once the tab has followed a foreign key: the tables on the way, the tab's own first, and which is on show), `held_by`, `production`, `edit_mode`, `uncommitted` (counts by kind and author, up to 20 rows), `not_run`, `typing` (the cell the user is typing in: a `table_query` waits for it to be left), `running`, `query`, `committed_shown` (ticked and struck rows kept from a commit). A call on the very cell or row the user is typing in is refused (`unsaved_changes`: tell them); a write elsewhere waits until they leave the cell. A refusal about a table tab carries `tab_state` too. A call is stopped (`tab_changed`, with `changed_since`) only by a change since the version you were last told that touches it; typing, scrolling and Load more never do. `expect_version` overrides the remembered one. An agent never told a tab's state is refused once, with it.
- **After edits,** `after_edit` (`message`, `no_longer_match`, `may_be_out_of_order`, `not_found`, `shows_typed_values`, `cannot_edit`), with `rows_match_sql: false` when `message` is there, says which rows are not what `sql` would return now.

### Check, then run

**`check { sql, connection | terminal, name? }`** (14h) says what Jnana would do with each statement and runs nothing:

```
{statements: [{sql, kind, allowed, needs, name, named_by, why?, code?}], access, production, confirms_commits}
```

- `kind` is `read`, `write`, `ddl`, `command` or `transaction`.
- `needs` is `nothing`, `approval` or `ask_to_run`. Since 16 Dec a write gives `approval` on every connection, Production included, or `nothing` where the agent has Always allow writes; a read-only connection refuses it (`ask_to_run`). SET, SHOW and transaction control give `nothing`. There is no `confirm` verdict (Jnana's questions don't apply to an agent's statement) and no `typed_name`. (Before 16 Dec: Ask before writes gave `approval`, `typed_name` on Production, `confirm` for an UPDATE or DELETE with no WHERE, TRUNCATE or a statement that commits by itself, and Read and write gave `nothing`.)
- A refused statement has `allowed: false`, a `code` (`no_access`, `read_only`, or `transaction_open` for a PostgreSQL statement that can't run in a transaction (VACUUM…) while one is open; `no_access` went with the access levels) and `needs: "ask_to_run"`.

`batch` runs `check` over its `run` steps before it starts. If a step would be refused, nothing runs and the answer says so with that step's code (`Nothing ran: …`), unless `stop_on_error` is false.

### Catalog tools (14f)

They read the database's catalog, show as a step in Activity, and send no SQL to the terminal.

| Tool | Does |
|---|---|
| `describe { object \| objects }` | Columns (type, nullable, key, default), indexes and constraints of one table or view, or up to 20 at once |
| `search_columns { query, types?, schema?, terminal?, reason? }` | Finds columns. The words match the column name (so "customer id" finds `customer_id`); `types` is a list of type-name parts. `schema` defaults to the terminal's current schema; `"*"` means all. At most 100 columns come back, with `partial` set when there were more |
| `relations { object, depth? }` | Foreign keys out of and into an object, `depth` 1 by default and 3 at most, across all schemas: `{references, referenced_by}` with edges `{from, columns, to, to_columns, on_delete}` |

**MCP resources.** The same catalog is offered as resources. `resources/list` gives `jnana://<connection>/schema` for each connected connection the agent may use, and `resources/templates/list` gives `jnana://{connection}/table/{object}`. `resources/read` returns JSON. A connection that is not connected is refused with `disconnected`; `open_terminal` connects it.

### Agent names (17g)

Several sessions of one program (two Claude Code windows) look the same to Jnana, so each agent session names itself, and Jnana shows that name and nothing else (the details are one click away, in AgentDetails).

**`register { name, purpose? }`** answers `{status: "registered", name, session}`.
- **The rule.** One word, a proper noun ending in "Bot": a capital letter, then letters and digits, at most 20 characters in all (`^[A-Z][A-Za-z0-9]{0,16}Bot$`), such as `RaviBot` or `OrdersBot`. Names are compared without case. `purpose` is one sentence (at most 300 characters), shown in the details.
- **First.** Every tool except `register`, `resume` and the catalog resources answers `needs_name` until the session has registered, and runs nothing. A resumed session keeps its name, so `resume` and the resource calls work before `register`.
- **Errors.** A name that breaks the rule is `bad_args`. A name another live session has, or one that left and can still resume (the grace, 14j), is `name_taken`, with `extra.suggestion` (a free name such as `Orders2Bot`) and a hint. `register` again with the same name answers `registered` again; with another name it is `bad_args` ("only the user can rename it").
- **Through the hello.** When the agent's first call is `register`, the bridge adds the name to its hello, so the first-connection dialog can name the agent. Without it the dialog says "An agent" and the name comes on the first step.
- **Renamed by the user.** The user can rename the session in AgentDetails (Rename…, under the same rule). The agent's next answer carries `renamed {from, to, by: "user", at}`, once. Rows made before keep the name they were made under (`agent_name` on Activity and history rows).
- **What the user sees.** The name alone, wherever an agent shows: the status bar, the strip, a terminal block's agent label, Agent activity, the results' Activity, cards and dialogs. Its AgentMark and the name open AgentDetails on a click: the program Jnana checked and its path, the folder it runs in (read by Jnana from the process, never given by the agent), the purpose, when the session started, its session id and what it holds. Allowed clients in Preferences stay matched by program name and path; the name is per session, not an allowance.

### Code mode (Phase 17)

**`codemode { code, reason, terminal?, wait_ms? }`** runs an agent's JavaScript in a sandbox inside Jnana and sends back only what the function returns. The design is Cloudflare's Code Mode, with Jnana's own runtime (QuickJS, crate `jnana-codemode`).
- **`code`** is an async arrow function in plain JavaScript: `async () => { …; return value; }`. At most 64 KB. **`reason`** is required, as on `run`; it is shown on the strip, the Agent page and Activity, and every step of the run carries it. `terminal` is the run's home terminal (default: the agent's terminal in front). `wait_ms` is how long the call waits before it answers `paused` (default 120,000, at most an hour; `wait_s` still works, on `wait` too); the run goes on after that.
- **Globals.** `jnana` has one function per tool (`jnana.run`, `jnana.search_objects`, `jnana.open_table`, …) with the tool's arguments and answer, except `codemode`, `wait`, `requests`, `resume`, `register` and `batch` (code is the batch). A call that did nothing throws a `JnanaError` with the usual `code`, `message` and `hint`: refused, declined, `needs_user` (while the user decides), `not_connected`, `reconnecting`, `no_answer`, `not_run` and `incomplete` (SQL with no terminator, which every run also says at the top of its answer). What is under way answers with `status` `running`, `pending`, `reviewing` or `waiting_for_connection`, so code checks `status` before reading rows; the user's own Esc or Cancel comes back as the answer (`completed_with_cancels`). Code can catch an error or let it end the run. `console.log` comes back as `logs`. There is no network, file or timer API.
- **Finding the API.** `codemode.search(words)` returns `[{path, summary}]`; `codemode.describe("jnana.run")` returns the function's TypeScript declaration, generated from the tool's JSON schema for its arguments and its declared answer (`agents/answers.rs`; table tools declare every field, the rest their main ones). Removed tools (`dry_run`, `set_autocommit`) are neither listed nor found. **Arguments:** every tool refuses one it doesn't take, by name (`bad_args`), and every tool that can be held names `wait_ms`.
- **Saved code.** `codemode.save(name, {description})` saves the code of the run that calls it; saving under an existing name replaces it, except a name this run has run with `codemode.run` (refused: it would replace that code with the run's own). `codemode.run(name, input?)` runs saved code inside the current run, `codemode.list()` lists it, `codemode.get(name)` returns it and `codemode.remove(name)` deletes it. At most 64 KB each and 200 pieces; over that, `save` throws with a hint. Any agent can use any saved code (`saved_by` is the client's name). It passes the same gates as the run's own code. It is never shown in the app, except one line in Preferences › Agents to clear it. Each of these is a step.
- **Every step is shown.** Each `jnana.*` call is a normal agent action: a block in the agent's terminal (its agent line ends "· code run c3, step 4"), a row in the tab's Activity for each statement it sends (no row for the run itself), a step on the Agent page, all with the run's reason. The gates are unchanged (since 16 Dec: the write card's Allow or Deny, Always allow writes, the Commit bar; no agent mode, access level or typed name). The JavaScript itself is never shown.
- **One run per session.** A second `codemode` call from a session whose run is alive answers `busy` ("wait for run c3, or stop it").

**Answers**

```
{status: "completed", run: "c3", result, result_note?, logs?, steps}
{status: "completed_with_errors" | "failed", run: "c3", failed, message, result, logs?, steps}
{status: "paused",    run: "c3", pending: [{step, tool, waits_for, request}], message, steps}
{status: "error",     run: "c3", error {code, message, …}, logs?, steps, not_run}
{status: "stopped",   run: "c3", by, message, hint?, logs?, steps, not_run}
```

- **`steps`** counts what happened: `{done, refused, declined, failed, waiting, not_run}`.
  - `declined` is only the user's own no (Don't run, Not now, Don't delete). A Stop is never counted as `declined`.
  - `refused` counts steps Jnana or the connection's safety refused: a refusal the code caught, and a statement Jnana would not send (its block `refused`, such as `\c` in an agent's terminal).
  - `failed` covers any statement error, including an `error` inside the answer or one of its blocks, and a statement Jnana didn't run because it had no terminator. A statement cancelled because the run was stopped is `not_run`, not `failed`.
  - `waiting` counts steps whose answer still waits for the user (`needs_user`, a pending card); they end `waiting_for_user`.
  - `not_run` counts steps that were cancelled (Stop, Release), timed out, or got no answer; they end `not_run`.
  
  `not_done` lists each step that did not end `done` with its `step` (its number in the run), `page_step` (its number on the Agent page, the `step` its blocks carry, when it has one), `tool`, `ended`, `block` and `error`. A step is never left out silently.
- **`not_run`** says what didn't happen: the step that was waiting or running when the run ended, and that the code after it did not run. A run that is stopped or waiting for the user is never `completed`.
- **`stopped`**, with `by`: `user` (the user's Stop code run, or the user releasing the connection, which the message says), `limit` (a limit of the next section; `message` names it with its value), `agent` (the agent stopped it, or left: "Code run c3 stopped: you left") or `jnana` (Jnana quit).
- **`result`** is cut over 100 KB, and `result_note` says so. A transaction the run left open is in `transaction`, in the same words as on `run` (open, writes, rows changed, who commits) plus the `terminal` it is in and `next` (`wait_transaction`, or `ROLLBACK` where nothing can be saved). When several are open, `transaction` is the first and `transactions` lists all of them. With none open the answer has neither key. Ending a run never commits or rolls back by itself.
- **Saved-code calls are steps.** `codemode.save`, `run`, `list`, `get` and `remove` are recorded as steps like any `jnana.*` call (a line on the Agent page with what the agent was told), and their object answers carry `step`.
- **Paused runs.** A step that needs the user (Allow / Don't run, Run it with the typed name, Run anyway, a Commit, a statement handed over with `ask_to_run`, or a dialog: allowing the client on its first connect) waits inside Jnana. A dialog's step waits as `approval` with `card: "dialog"` and Jnana's question as its `message`; when the user answers, the step carries on (a no throws `declined`). If `wait_s` passes first the answer is `paused`; `pending` lists the steps that wait, each with `step`, `tool`, `waits_for` (`approval`, `ask_to_run`, `commit`; a `delete_file` card waits as `approval`) and a `request` saying what the user was asked and where: `{card, message, terminal | file, sql?, name | path?}`. `card` is `approval_card` (Allow or Don't run, or the typed name), `handed_over` (a statement from `ask_to_run`, which runs only if the user runs it), `commit` (the transaction waits for Commit or Roll back), `table_card` (the write card of a `table_edit`, with `file`), `user_transaction` (a write held for the user's own transaction) or `delete_card` (Delete or Don't delete, with `file` and `path`). `terminal` or `file` is the title of the tab where it waits (the key says which kind); `sql` and `name` are the statement and its name where the agent gave them. `delete_file` counts as waiting for the user while its card is open. The run stays alive. `wait { run: "c3", wait_s? }` (default 120) waits again and answers like `codemode`; in code mode `wait` takes `request` or `run`, neither required alone. `stop { run: "c3" }` ends it: the running statement is cancelled, a waiting card closes, and the answer is `stopped`, `by: "agent"`.
- **The agent leaves.** (A clean goodbye frees the session at once; a drop keeps it for the grace: see "Answers tell the truth; leaving; dead links".) When the agent's client disconnects, its run stops at once (`by: "agent"`); the connection's release ends it too; Jnana quitting ends it `by: "jnana"`, which the agent learns on `resume` or its next call. A run that was alive at a quit is marked stopped by Jnana at the next start.

**Limits** (Preferences › Agents › Code runs; a run takes the values in force when it starts):

| Limit | Default | Setting range |
|---|---|---|
| Code time: JavaScript running, not waits for the database or the user | 30 s | 1 to 600 s |
| Whole run: while the agent is present, not counting waits for the user | 30 min | 1 to 480 min |
| Memory: the run's JavaScript heap | 64 MB | 16 to 256 MB |
| Steps: calls of `jnana.*` | 200 | 1 to 2,000 |

Reaching a limit ends the run as `stopped`, `by: "limit"`.

**The debug reference.** Every Activity and history row a code run made carries, unseen, `code_run`, `code_step` and `code_sha` (and `code_saved`, the name, for a step made inside saved code). The code is kept by hash in `<config dir>/agent-code/runs/<sha>.js`, with an index of runs in `runs.jsonl`, pruned with Activity's retention. Clearing saved code in Preferences never removes run records.

**Who ran it.** A statement you run in a tab while an agent's step is there (its write may be waiting) is yours in Activity, History and the tab: only the agent's own runs carry its name and step.

**What Activity's export says about a row (phase 23).** Beside the agent's name, reason and the debug reference, a row's export object (`ActivityEntry::export_json`, one line of a `.jsonl` export) carries, when they apply:
- `cancelled_by`, who stopped the statement: `{"by":"user"}`, `{"by":"agent","agent_name":"RaviBot"}` (the registered name, as above) or `{"by":"jnana"}` (on nobody's request). In a run answer's `error`, `cancelled_by` stays a plain word (`"agent"` or `"user"`); the object is the export's.
- `note`, what Jnana says about the row: `{"tone": ..., "text": ...}`, with tone `warning`, `unknown` or `muted`. It carries, for example, "Outcome unknown" (tone `unknown`) on a statement the session's loss cut off, "Rolled back with transaction N" (`muted`) on one the loss rolled back, and the note when Jnana rewrote the statement before sending it (Oracle's LIMIT as FETCH FIRST, `muted`) or any other note Jnana makes about how a statement ran (`warning`).
- `txn`, the number of the transaction the statement ran in. It is unique per connection and never reused, and the statement that ends a transaction carries the one it ended, so every row of a transaction can be matched to how it ended by this number, never by its SQL text or its time.

### One agent per connection (14i)

- An agent session holds a connection from its first `open_terminal` or `open_file` there. Another agent session gets `connection_busy` (the message names the holder by its registered name and says since when), and Activity shows a "busy" line. When the holder has left, it also says when it frees ("frees HH:MM +05:30 unless that agent resumes"): the error has `frees_at`, and the hint says to Release or wait until then. `list_connections` says it too.
- `list_connections` shows `busy_by {agent, since}` and `held_by_you`, and `always_allow` (what the user has always allowed this agent there).
- `open_terminal` never hangs on a terminal the user took over: it says what it waits for, and `list_tabs` shows left terminals. It opens its session at once, waits the whole `wait_ms` for the macOS keychain, and answers `waited_ms` and `connection_status`; every call carries `agent_mode`. `run_file` says it is waiting for the keychain before any card appears. The agent's status reads Working while a terminal opens.
- Files and `list_tabs` say `saving: true` while autosave's write is pending; a file back at its saved text is not unsaved.
- The hold ends when:
  - the last terminal or file the session has there closes;
  - the user clicks **Release** (on the strip or on the Agent page);
  - the session expires;
  - agents are turned off.
- Holds are saved with the session, so they outlast a dropped connection within the grace, and a Jnana restart.
- The rule is always on. The Preferences switch "One agent per connection" is gone (17j), and Jnana no longer reads `one_per_connection` from an old preferences file (it loads and drops it). Several agents may be connected at once, each on its own connections.

### Sessions and resume (14j)

- Jnana gives each client a session token (`as_…`) on its first call, bound to the client and its program. `open_terminal` returns it, and `list_tabs` shows it as `held_session`. The bridge keeps it and sends it again with its hello after a reconnect; the first answer then carries `resumed`.
- Sessions are saved in `<config dir>/agents/sessions.json`. After a drop (no goodbye), a session stays for 15 minutes (the grace), and its terminals show "not connected". A clean goodbye ends the session at once, unless the agent left its own transaction open: then only that connection stays held for the grace (see "Answers tell the truth; leaving; dead links").
- **`resume { session }`** takes a session back: `{session, name, terminals, files, requests, notes, code_runs?}` (the session keeps its name; a session the user renamed resumes under the new one). `code_runs` holds the session's code runs that ended while the agent was away and whose end it never got (stopped because it left, or by Jnana's quit), oldest first, each in the shape of its answer (`status: "stopped"`, `by`, `message`, `not_run`, `steps`, plus `ended_at`), and `notes` gets a line for each ("Code run c4 ended while you were away: …"). Each is told once. A run that Jnana's quit ended before this start is told from its record: `by: "jnana"`, `ended_at`, `during` (the step that was running, or null when it is "not known": Jnana closed without a clean quit), `not_run` and a hint to check what its steps did (`read_terminal`) before running it again, since an open transaction was not committed. Only the session's last such run is told. Each terminal has its handle, title, connection, blocks, the last block, whether it is running, its transaction, and `transaction_lost: {writes}` if the transaction did not survive. A wrong client or an expired token gives `no_session`.
- **`list_tabs { resumable: true }`** lists every disconnected session of the same client name and program within the grace, even while that session still holds a connection. So a second agent of the same client (a second Claude Code, say) can see and resume the first one's detached session. That is the current design: the client name and program are the identity, not the individual agent.
- Jnana saves the sessions when it quits, including a quit from outside the app. A resume after a quit then reports `transaction_lost` and the note.
- Every clock time an agent reads is the computer's local time, as the screen shows it, with its offset ("16:49 +05:30").
- `notes` explain what changed: "Jnana restarted at 16:49 +05:30: the open transaction in t1 (2 writes) was rolled back", or that a connection was closed and reopened.
- Resume reopens the connections that hold the session's terminals. The tabs that moved are numbered again after the session's own handles.
- A transaction never survives a restart. `transaction_lost` says so, and keeps saying so on a later resume while the terminal still shows the rolled-back line.

### Terminals (14k)

- `open_terminal` always sends `reused` and `adopted` (both false on a fresh open). It reuses the agent's terminal on that connection (`reused: true`). If a terminal of the same client expired or is resumable, it adopts it (`adopted: true`, with the last blocks). `new: true` opens another one instead, up to the cap.
- **`focus`.** `open_terminal { focus }` is false by default: the terminal opens behind and never moves the user's front connection or tab. `focus: true` brings it to the front, and so does the agent's first run in it. `run` with no terminal opens one itself (see "What the user sees").
- **Connecting.** `open_terminal` never answers `connected: true` early. A terminal that is not connected yet answers `connected: false`; `run` on it sends nothing and says to call again. In the terminal, opening holds its lock only briefly, every step after login has a timeout, and a cancelled open leaves no session behind. A connect that takes longer than 25 s fails in the terminal with its reason and a Retry.
- **Waiting for the keychain.** If the connection's saved password is still being read from the macOS keychain, `open_terminal` answers `connected: false` with `waiting_for: "keychain"`, the message "Waiting for macOS keychain access (answer the keychain prompt)" and `retry_after_ms: 3000`. `run` on such a terminal answers with code `connecting`, the same message and `retry_after_ms`. The agent tells the user, then calls again once `list_tabs` says the terminal is connected.
- **Keychain denied.** If the user denies keychain access, connects fail with "Couldn't read saved passwords from the macOS keychain: <error>". The user can ask again from **Preferences › About › Passwords › Try again**.
- The cap is **Preferences › Agents › Terminals per agent per connection**: 1 to 5, 2 by default. Past it, `too_many_terminals`.
- `close_terminal { terminal, force? }` closes one. It refuses with `transaction_open` while the terminal runs or has a transaction open. `force` stops it, rolls back and closes; it is never allowed on Production.
- `rename_terminal { terminal, name, reason }` names one of the agent's own terminals, so the user can tell what it is for. The tab shows the name at once, everywhere a title shows, without coming to the front; Activity gets a step with the old name, the new one, the agent and the reason. The name is kept with the terminal across restarts and when the agent resumes its session, and Jnana's numbering never overwrites it; when another session adopts the terminal (`adopted: true`), an agent's name ends and Jnana's comes back, while one the user gave stays. Its handle and id stay, and `list_tabs` says the new title. Refused with `bad_args`, nothing changed: a terminal the agent didn't open, one the user named (the name is theirs; the user can rename or clear an agent's), a name another terminal shows, an empty or many-line name, one over 60 characters, or one that reads as a handle or id. Answer `{step, status: "renamed", from, to, terminal, id, handle}`.
- A `terminal` given by title must match one terminal only, among the agent's own and the user's: two of the same title are refused (`bad_args`), so name them by handle or id.
- `list_tabs` adds `handle`, `session` and `idle_for`: seconds since the last run or block ended, null only while it runs or when unknown.
- **Edit schema tabs (phase 35).** Listed in `files` with `kind: "edit_schema"`, `handle`, `id`, `title` ("orders, edit schema"), `table`, `connection` and `line` ("orders, edit schema, 4 changes waiting for the user"; a table not created yet has no `table`). No tool reads, edits or applies a draft: a call naming the tab is refused with `bad_args` like a schema tab's, and the hint says to change a schema with DDL in the agent's terminal, which the user decides on.
- **Schema tabs (phase 34).** The user's schema tab of a table (its columns and relations, drawn) is listed in `list_tabs`' `files` with `kind: "schema"`, `handle`, `id`, `title` ("orders, schema"), `table` ("public.orders") and `connection`: no rows, SQL or transaction. An agent has no tool to open one, and no tool works in one: a call whose `file` or `terminal` names it (by handle, id or title, or by the table's name when no other open tab has it) is refused with `bad_args`, nothing done, and the hint names the table tab (`open_table`), `describe` and `relations`.

### Reconnecting (phase 15)

When a terminal's server stops answering, the agent can reconnect by itself, in plain sight. It never enters or sees a password and never edits the connection.

**`reconnect { why, terminal?, connection? }`**
- **`why`** is required (at most 300 characters). The user reads it in the terminal's strip and in Activity.
- **Which one.** `terminal` is one of the agent's own (handle `t1`, id or title; the latest it opened by default). `connection` (name or id) reconnects a connection without a terminal; its access and the one-agent hold are checked like any tool's.
- **Limits.** Up to 3 attempts per call, the second 2 s and the third 5 s after the one before; then the agent may call again 30 s later (`retry_after`). Each attempt waits at most 60 s for the server. A refused password is never sent again by an agent: `reconnect` is not run until the saved password has changed since the refusal (`refused_at`), which only the user's Enter password… does.

| Answer | Code | Fields |
|---|---|---|
| `connected` | (none) | `connection`, `pid`, `attempts`, `by: "agent"`. When the terminal was already connected: `attempts: 0`, no `by`, and a note that nothing was tried |
| `not_connected` | `disconnected` | `reason` (`not_answering`, or `failed` for any other error, which isn't retried), `detail` (the server's words), `attempts`, `retry_after` (HH:MM:SS), `retry_after_ms`, `note`. Called again before `retry_after`: `attempts: 0` and the note starts "Not tried" |
| `stopped` | `declined` | `by: "user"`, `attempts`, `note`: the user pressed Stop, nothing ran |
| `not_run` | `needs_user` | `reason: "password_refused"` with `refused_at`, or `reason: "needs_password"` (`needs: "password"`) |

`message` is the same as `note` in every error answer. `connection_merged` is added as for every tool (see Names and handles).

**`run` reconnects by itself first** when its terminal's session was lost, its connection closed or failed, or its server wasn't answering (the session no longer answers a round trip), within the same limits and with the run's reason as the `why`. On success the run goes on and its answer adds `reconnected` (the connected answer above). On failure the run answers the reconnect's error with its message starting "Your run didn't run: " and nothing runs. A refused password, a failed open or a Production waiting for Connect is not retried by `run`: it answers as before.

**What the user sees.** The terminal's strip says what the agent is doing and has Stop; the prompt's pill reads "Reconnecting… 2 of 3 · Claude Code"; the transcript gets a line per attempt (with the server's words), then a "Reconnected by …" line or why it ended; the status bar says "Claude Code is reconnecting {name}’s terminal · attempt 2 of 3"; and Activity gets an entry with who, why, and the exact answer the agent got. Stop ends the attempts at once and the agent is told `stopped`.

### Transaction state from the server (14n)

After each statement the user runs, Jnana asks the server on the same session whether a transaction is open and whether it wrote. This is not recorded in History or Activity. A plain read outside a transaction is not asked about.
- PostgreSQL: `txid_current_if_assigned()`, and a check whether the transaction has started, so `BEGIN` followed by an `UPDATE` that changed 0 rows stays open (issue #111).
- MariaDB: `@@in_transaction`. It needs no privilege, and says only whether a transaction is open, not whether it wrote (no "wrote" signal), so writes there are counted by Jnana alone.
- MySQL proper has no server check; Jnana's own count stands. On MySQL and MariaDB the statement's warnings are read before any follow-up query, so the follow-up doesn't clear them.
- Oracle: `DBMS_TRANSACTION.LOCAL_TRANSACTION_ID`.

The server wins when the two disagree. A transaction the server says is open, with writes Jnana did not count, shows as "writes not counted" (`transaction.writes` is null and `uncounted` is true). A transaction the server says has ended clears the counts.

### Database layer

- `jnana_db::agents::AgentPrefs` is stored in preferences under `agents`.
- `Connection::open_terminal_for(.., Some(AgentSession))` opens an agent's terminal:
  - Read-only access applies per run (phase 9): `UserSession::set_runner(Runner::Agent)` before the agent's runs. Then `mode()` adds the agent's read-only flag, and the session switches the server to read only (Postgres, MySQL). The user's runs in the same terminal keep their own access.
  - A refusal that is due to the agent's access gets its own message.
- The session's tracer tags Activity entries with an `AgentNote` (name, reason). The reason is set per run with `UserSession::set_agent_reason`.
- On Oracle, several statements on one line (`a; b; c;`) run as separate statements, each with its own block. A PL/SQL block still runs to its `/`.
- Catalog reads (14f): `Connection::all_columns(schema?)` and `foreign_keys(schema?)` read every column or foreign key in one query per engine, through the metadata scheduler (`MetaTicket`), with system schemas left out (`jnana_db::catalog::{CatalogColumn, ForeignKey}`). Oracle before 23ai gives no column defaults in bulk.
- Savepoints (14e) and the server's transaction state (14n) are in `crates/db/src/savepoint.rs` and `session.rs` (`ServerTxn`).

## Guides for agents

The MCP `instructions` (`agents/bridge.rs`) hold only what an agent needs first, under 4,000 characters (a client may cut them there). The rest is here, and an agent reads each guide by name with `codemode.describe("table tab")`; `codemode.search` finds them too. The app reads them from this file (`agents/guides.rs`), so there is one text: edit it here, between the `guide:` marks.

<!-- guide: code -->
### Code

One task is one `codemode` call. Put all its queries in one async function, read a result's rows and decide the next query from them, loop over ids or tables, and handle an error with `try`/`catch` and go on. Call again only when you must think about what came back or ask the user. Each query is still its own step the user sees: give it its own `reason` and `name`, and don't glue statements into one `sql` string.

**What a run answers.** `blocks[]`, one per input: `status` (ok, error, refused, cancelled, …), `error` (code, message, sqlstate, …), `output` (the terminal's text, long values cut) and, for a result of your own run (not of what the user ran), `columns`, `types`, `rows` (objects keyed by column; a repeated name becomes `name_2`), `row_count`, `rows_truncated` (with `rows_note` on how to get the rest; one answer holds at most 2 MB of them, newest blocks first). Values are whole but for long binary and hidden ones (`values_not_shown`); a block with several statements has the last result's rows. Keys are the database's names (Oracle writes them in capitals); `row.id` also finds `ID` unless a column is spelled `id`. A value is a number or boolean only when every value of its column is exact as one; decimals, big integers, dates and text are strings; NULL is `null`. Read values from `rows`. A text value you put into the next query needs quotes, with its own quotes doubled: `'${v.replaceAll("'", "''")}'`. `run_file` has the same on each of its `statements`. A statement that wrote gives `rows_changed`. Every answer also carries `now` (your connections, open transactions and whose, what waits for the user) and `since_last_call` (what the user, you or Jnana did meanwhile, with `by`): read them instead of asking again.

**What throws and what answers.** A call that did nothing throws `JnanaError` (`declined`, `refused`, `not_connected`, `needs_user`, …). A statement the database rejected does not throw: the answer says `status: "failed"` and the block has its `error`. Check it before using `rows`.

**Cards.** A write waits for the user's Allow inside the call, as long as the user takes: your code pauses at that line and goes on with the answer; nothing is lost. So does a question, a handed-over statement (`ask_to_run`), a table tab's card, a Commit and anything held while the user decides. `codemode` answers `paused` after its `wait_ms`: `wait { run }` picks it up. Only a `wait_ms` your own code passes to a call ends that step earlier; a Stop, your leaving or a limit ends the whole run, and the answer says which. When a run ends, whatever of it still waits closes (a card, a handed-over statement, a held call), so await every call. `async: true` is no help in code: a request still waiting for the user when the code ends closes with it and won't run (the answer says so), so call without it and await the answer. A card whose write joins a transaction of yours that is rolled back meanwhile (the idle rollback) is taken back: `not_run`, and start the writes again. With no card up, the next write or COMMIT throws `transaction_lost` instead of going out without the earlier ones.

**Long answers.** `describe` and `search_objects` can be very long (columns, indexes, constraints): return what you need from them, such as names and types, not the answer (first example below).

**Limits.** 200 `jnana.*` calls, 30 s of JavaScript (waits for the database and the user don't count), 30 minutes in all (waits for the user don't count). Return only what you need: the returned value is cut at 100 KB.

Explore a schema, then query it:

```js
async () => {
  const t = await jnana.open_terminal({ connection: "Shop", reason: "Look at invoicing" });
  const found = await jnana.search_objects({ query: "invoice", terminal: t.handle });
  if (found.objects.length === 0) return "no invoice tables";
  const about = await jnana.describe({ objects: found.objects.slice(0, 5).map(o => `${o.schema}.${o.name}`), terminal: t.handle });
  const r = await jnana.run({ terminal: t.handle, sql: "select status, count(*) as n from invoices group by status;", name: "Invoices by status", reason: "See what states invoices are in" });
  const tables = about.objects.map(o => o.error ? `${o.object}: not found` : `${o.schema}.${o.name}: ${o.columns.map(c => `${c.name} ${c.type}`).join(", ")}`);
  return { tables, states: r.blocks[0].rows };
}
```

The next query from the last one's rows:

```js
async () => {
  const late = await jnana.run({ connection: "Shop", sql: "select id, customer_id from orders where due < current_date and shipped_at is null;", name: "Late orders", reason: "Find late orders" });
  const orders = late.blocks[0].rows;
  if (orders.length === 0) return "nothing is late";
  const ids = [...new Set(orders.map(o => o.customer_id))];
  const who = await jnana.run({ sql: `select id, email from customers where id in (${ids.join(",")});`, name: "Their customers", reason: "Who is waiting" });
  return { late: orders.length, customers: who.blocks[0].rows };
}
```

A check over many tables, with a short summary:

```js
async () => {
  const tables = ["orders", "order_lines", "customers"];
  const summary = [];
  for (const table of tables) {
    try {
      const r = await jnana.run({ connection: "Shop", sql: `select count(*) as n, coalesce(sum(case when created_at is null then 1 else 0 end), 0) as no_date from ${table};`, name: `Check ${table}`, reason: `Count rows of ${table} without a date` });
      const block = r.blocks[0];
      const missing = Number(block.rows?.[0]?.no_date ?? NaN);
      if (block.status !== "ok") summary.push({ table, error: block.error.message });
      else if (Number.isNaN(missing)) summary.push({ table, error: "the count didn't come back" });
      else if (missing > 0) summary.push({ table, ...block.rows[0] });
    } catch (e) {
      summary.push({ table, error: e.message });
    }
  }
  return summary.length ? summary : "every table is fine";
}
```

A write, looked at before it is kept:

```js
async () => {
  const w = await jnana.run({ connection: "Shop", sql: "update jobs set status = 'queued' where status = 'stuck';", name: "Queue stuck jobs", reason: "Queue the stuck jobs again" });
  const block = w.blocks[0];
  // No count (a DO or CALL) is no reason to keep it.
  const keep = block.status === "ok" && typeof block.rows_changed === "number" && block.rows_changed <= 20;
  await jnana.run({ sql: keep ? "commit;" : "rollback;", reason: keep ? "Keep the change" : "Too many rows: undo it" });
  return { changed: block.rows_changed, kept: keep };
}
```
<!-- /guide -->

<!-- guide: table tab -->
### Table tab

**Purpose.** Looking at one single table's data and editing it.

**Common uses.** Find rows by filtering and sorting; read a record; mark rows for the user with a note; fix a few values; add or delete a few rows.

**Another tab fits better** when the work joins tables, is SQL you want to keep (query tab), or is a quick look or a live fix while talking with the user (terminal tab).

**Functions.** `open_table`, `table_query`, `table_read`, `table_mark`, `table_edit`, `table_commit`, `table_rollback`, `list_tabs`.

Every answer has `tab_state`. Read it before changing anything: the user may be editing. A call throws `tab_changed`, running nothing, when something it depends on changed since you looked; data says what. Name rows by key. `tab_state.table` is the table on show: the user can follow a foreign key in the tab, and then rows, keys and your next call are of that table.

`table_edit` (`cells`, `add`, `delete`) waits for the user's Allow on a write card (unless Always allow), then runs at once in the tab's transaction; nothing is saved until you `table_commit`. A failure rolls the whole transaction back. `undo` takes back one change of yours by its id; `table_rollback` takes back all of them. The user can Stop your call at any point.

```js
async () => {
  const t = await jnana.open_table({ table: "public.orders", connection: "Shop", reason: "Look at the stuck orders" });
  await jnana.table_query({ file: t.handle, filters: [{ column: "status", op: "=", value: "stuck" }] });
  await jnana.table_edit({ file: t.handle, cells: [{ key: { id: 5003 }, column: "status", value: "queued" }], reason: "Queue it again" });
  return jnana.table_commit({ file: t.handle, reason: "Keep the fix" });
}
```
<!-- /guide -->

<!-- guide: query tab -->
### Query tab

**Purpose.** Managing queries in a file: one or several, for exploration, for editing or making changes, or a migration script, saved, come back to, changed a little and run again. It serves live debugging too, when what is debugged is the queries themselves.

**Common uses.** A report being worked out; a set of related checks; a data fix the user reads before it runs; a migration script.

**Another tab fits better** when you look at or edit one table's rows (table tab), or won't need the statements again (terminal tab).

**Functions.** `open_file`, `read_file`, `edit_file`, `save_file`, `run_file`, `release_file`, `move_file`, `rename_file`, `delete_file`, `explain`, `export`.

A run that writes asks on a card in your terminal on that connection: `open_terminal` there first. The file has its own session, so `COMMIT` it from the same file.

```js
async () => {
  const f = await jnana.open_file({ path: "reports/late_orders.sql", connection: "Shop", text: "select id from orders where due < now();", name: "Late orders", reason: "Keep the late orders check" });
  return jnana.run_file({ file: f.handle, reason: "Count the late orders" });
}
```
<!-- /guide -->

<!-- guide: terminal tab -->
### Terminal tab

**Purpose.** Live debugging, one of the simplest ways to work together with the user live, especially when there is no file involved and you won't need the queries back.

**Common uses.** Reading what is in the database while talking; checking a theory; the client's own commands (`\d`, `SHOW TABLES`); a one-off write with `COMMIT` or `ROLLBACK`.

**Another tab fits better** when the queries should be kept (query tab), or one table's rows are to be looked at and edited (table tab).

**Functions.** `open_terminal`, `run`, `read_terminal`, `stop`, `close_terminal`, `rename_terminal` (say what it is for; a name the user gave stays), `ask_to_run`, `annotate`, `show_as`, `export`, `wait_transaction`.

```js
async () => {
  const t = await jnana.open_terminal({ connection: "Shop", reason: "Look at the queue" });
  return jnana.run({ terminal: t.handle, sql: "select status, count(*) from jobs group by 1;", reason: "See what is waiting" });
}
```
<!-- /guide -->

<!-- guide: writes -->
### Writes

You see every saved connection, Production too, and your access is the same on each (`access`: `ask_writes`, or `read_only` where the user marked the connection read only, and there writes are refused). Once the user allowed you, you may work on any connection and in any terminal, the user's included, under one set of rules. You run your statements in your own terminal (`open_terminal`, then `run`) or in one of the user's (`run` with its `terminal`): your reads run at once; each write you run waits for the user's Allow or Deny on one write card, the same on every connection (`check` says beforehand what a write needs): `run` answers with status `approved`, `declined` or `no_answer`. The card's Always allow lets your later writes run without asking on every connection, Production too, until the user revokes it (a read-only connection still refuses them). Jnana's safety questions (no WHERE, TRUNCATE, a statement that commits by itself, EXPLAIN ANALYZE that runs) never stop your statements: the write card or Always allow writes decides.

There is no autocommit, on any engine or connection: every write waits for COMMIT. A write of yours is not committed: it stays in your own transaction (the answer says so, `next: COMMIT`) until you send COMMIT, or ROLLBACK to undo it (in a table tab: table_commit, table_rollback); Jnana rolls back a transaction left idle. A write the user allows carries permission to commit it: you never ask to commit, your COMMIT or ROLLBACK of your own writes runs without a card, and a statement that commits by itself (DDL on MySQL and Oracle) is saved at once and is covered by its write's Allow. PostgreSQL statements that can't run inside a transaction (VACUUM, CREATE INDEX CONCURRENTLY, CREATE DATABASE) also take effect at once, and are refused while a transaction is open: COMMIT or ROLLBACK first. While the user has a transaction of their own open in a terminal, you work in it: plain reads run, everything else (COMMIT and ROLLBACK included) asks them unless they always allow your writes, it joins or ends their changes, and BEGIN isn't sent. In a file or table tab nothing of yours runs into their transaction: wait until they commit or roll back. PL/SQL blocks, DO blocks and procedure calls are writes too: the same card, and Always allow writes covers them.

A transaction of your own (your BEGIN, or a write of yours) is yours to end with COMMIT or ROLLBACK (table tab: table_commit, table_rollback) (`opened_by: agent`, `next: COMMIT`). When the answer says `waits_for_user` (`next: wait_transaction`), the user commits or rolls back in Jnana: call `wait_transaction` to learn how it ended.
<!-- /guide -->

<!-- guide: waiting -->
### Waiting for the user

A status `needs_user` answer means the user must answer something in Jnana first (`needs`: `allow_client`, `dialog_open` or `user_deciding`): tell the user, then call again after `retry_after_ms`. While the user is deciding in Jnana (Preferences, any dialog or popover, the palette, or a prompt waiting for them: a write card, a Run box, a question), no action of any agent starts: a call that acts (SQL, reads included; tabs, terminals, files) holds until they are done, then goes on as usual. If its wait (`wait_ms`) ends first it answers `needs_user` with `needs: user_deciding`, what is open, and `not_run`: nothing ran. A run already going on finishes. Reading what you have (`read_terminal`, `read_file`, `list_tabs`, `wait`, `requests`) still answers, and `stop` always does.

`codemode` answers `completed`, `paused` (a step waits for the user; the run goes on: `wait { run }` picks it up, `stop { run }` ends it), `error` or `stopped`, with its steps counted and what did not run. One code run per session at a time. `ask_to_run`, `run` (waiting for approval), `table_edit` and `wait_transaction` take `async: true` to return a request at once; `wait { request }` collects it, `requests` lists yours. Only when you want the user to run a statement themselves (it waits in their terminal's prompt, the run is theirs, under their rules; if they don't run it before the wait ends you hear `not_run`, `no_answer`), use `ask_to_run`.
<!-- /guide -->

<!-- guide: files -->
### Files and names

Terminals speak the engine's own client: psql meta-commands (`\d`, `\dt`), mysql (`SHOW TABLES`, `DESCRIBE`), SQL*Plus (`DESCRIBE`). Before writing SQL, `describe` (up to 20 objects at once), `search_objects`, `search_columns` and `relations` read the catalog (no terminal is needed: `connection` says which, where it isn't clear), and `check` says what each statement would need without running it; terminals and files have short handles (t1, f1) you can pass. `explain` shows a plan. `annotate` points at rows (block `"last"`). For longer scripts, `open_file` makes a `.sql` file the user edits with you: `edit_file` changes lines (`read_file` first; the user may type), `run_file` runs it.

Name your queries: give `name` on `run`, `ask_to_run`, `explain`, `open_file`, `edit_file` and `run_file` (one per statement, a list for several): a short, sentence-case name that says what the query finds or changes, like "Failed payments this week". Jnana writes it above the query as a `-- jnana:` comment, so the user finds your queries by name. A statement you leave unnamed gets Jnana's own name (`named_by: jnana`); more names than statements are refused (`names_extra`). A name the user gave a query is kept ("kept the user's name"), as is any other comment above it ("kept the existing comment"). `read_file` and `read_terminal` return each query's name.
<!-- /guide -->

<!-- guide: sessions -->
### Sessions and terminals

`list_connections`, `describe`, `wait`, `stop` and `resume` are also direct tools. An answer's `step` is that call's number in the Agent page's Activity list, where the user sees it with your reason; refer to it as "step N" when you tell the user what you did. Every answer about a tab carries `connection_state` (`state`, `read_only`) and `transaction` (`open: false` when none; null while a statement still runs): read them before your next statement. Your first answer, also after a reconnect, carries `app_state`: your connections, their states, open transactions, your tabs and what waits for the user. Status `not_connected` or `reconnecting` means nothing was sent (`not_run`); `needs: password` means only the user can give it, `needs: user_connect` that the user stopped the connect. Otherwise your call connects a connection that isn't connected, Production too: just call.

`open_terminal` returns your session token: keep it. After a disconnect, calling again resumes your session by itself; in a new MCP connection, `resume { session }` takes your terminals back (`list_tabs` with `resumable: true` if you lost the token). Reuse your terminal: `open_terminal` gives back the one you have on that connection. Open a second one (`new: true`) only for parallel work, and `close_terminal` what you no longer need when you are done. While you work on a connection another agent is refused there (`connection_busy`), and so are you where another agent works: ask the user to release it, or wait.
<!-- /guide -->

## Not in this phase

- Handles and async requests are not saved across a Jnana restart (sessions, holds and terminals are; see Sessions and resume).
- Windows (no Unix socket; the module is `cfg(unix)`).
