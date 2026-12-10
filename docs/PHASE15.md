# Phase 15: duplicate connections

The same database ends up in Jnana's list twice. The user types "Local Oracle" by hand after a scan already found `APP@localhost/FREEPDB1`, imports from DBeaver what a scan brought earlier, or saves "Ledger copy" without changing it. The two copies then split everything that belongs to a connection: history, scripts, pins, open tabs, an agent's permissions and its hold. Worse, they can disagree about safety. One says Production, asks before commits and gives agents no access; the other says nothing and lets an agent write.

This phase catches a duplicate before it is saved, merges the harmless ones by itself with an Undo, and asks only when the two copies differ in something that matters for safety.

Status: **built** (10 Dec 2026), parts 15a to 15g built and tested, plus 15h (the terminal not connected and the agent's reconnect, added); QA rounds 1 to 3 passed on screen, the last on-screen round is paused. The plan follows the canvas "Jnana: duplicate connections" (https://claude.ai/artifact/RJZbvJ5nQWC6o954JtKK7D, version 6, approved by the project owner on 9 Dec; source in `docs/prototype/connection-dedupe/project/`) and the decisions below, which answer the canvas's "Still open" list.

This phase is mostly UI, so everything visual was drawn first, as the standing rule asks. It adds no shortcut and no Preferences entry (decision 12).

## What the code does today (evidence)

| # | What the code does | Consequence |
|---|---|---|
| E1 | `Discovery::import` (`connections/src/discovery.rs`) matches a found candidate against the saved profiles. A found profile gets the new place added. A profile the user made is left alone: its key is only counted. | A scan never makes a second copy, but a user's own profile never learns "also found in SQL Developer", and its scripts and history counts are dropped |
| E2 | `dbeaver::plan` marks a connection that is already saved "Already in Jnana: adds N scripts", unticked. | It matches by `found::key` only. It doesn't say when the saved one has different safety |
| E3 | The New connection and Edit connection dialogs don't check. Duplicate… (`dialog/mod.rs`, `duplicate_of`) copies everything as "X copy". | Case (b) is born here: the found `APP@localhost/FREEPDB1`, then "Local Oracle" typed by hand. Saving a duplicate unchanged is case (a) |
| E4 | `jnana_db::found::key` lowercases the whole string, including the user and database. It treats "", `localhost`, `127.0.0.1`, `::1`, `0.0.0.0`, `host.docker.internal` and any `127.x` as one host. Behind an SSH tunnel the loopback host is replaced by the tunnel host. A TNS alias counts as its alias when host, port and service are empty. TLS isn't in the key. | MySQL and PostgreSQL names that differ only in case would match, which is wrong on a case-sensitive server. Oracle's unquoted names are the only ones that really ignore case |
| E5 | A found profile remembers `origin.key`, fixed when it was imported. Discovery compares candidates with that stored key. | Edit its host or user, and later scans compare against the old key. Changing `key()` also makes every stored key stale |
| E6 | Per-connection data is keyed by the profile's `Uuid` in several places. |  A merge has to move all of them (see 15b to 15e). |

Where the data lives, by the code:

| Data | Where | Owner |
|---|---|---|
| Profile, password in the keychain | `jnana_db::store`, `ProfileStore` (`connections/src/profiles.rs`) | db-owner, shell-owner |
| Run history and kept results | `jnana_db::history` (SQLite, `connection` column) | db-owner |
| Favourite tables | `FavoriteTable.connection` in `db/src/store.rs` | db-owner |
| Agent access, Always allow | `AgentPrefs.per_connection: BTreeMap<Uuid, AgentAccess>` (`db/src/agents.rs`) | db-owner |
| Agent sessions, holds, terminal handles | `sessions.json` and the Hub (`app/src/agents/`) | shell-owner |
| Open tabs, terminals, drafts, scratch | `session.txt` (`SavedTab`), `conn_tabs.rs` | shell-owner |
| Script folders | `crates/scripts` (`ScriptSettings.folders(conn)`) | shell-owner |
| Pins | `pin_key(connection, …)` in `query/src/pins.rs` | query-owner |
| Discovery places and counts | `ConnectionProfile.origin` (`Origin.sources`, `scripts`, `history`) | db-owner, shell-owner |

## Decisions (the project owner's answers, 9 Dec)

1. **Same target** = engine, host, port, database or service, and user, with SSH handled as `found::key` handles them today. The password is not part of it. TLS is not part of the identity: the same host, port, database and user is the same target whatever the TLS setting (decision 13 makes a TLS difference a safety difference).
   - `localhost`, `127.0.0.1`, `::1`, `0.0.0.0` and `host.docker.internal` are one host. The host is case-insensitive.
   - Case is ignored only for Oracle unquoted users and service names. MySQL and PostgreSQL users and databases compare exactly.
   - A proxy user `A[B]` is not equal to `A`.
2. **Automatic merge, with Undo, when nothing safety-related differs.**
   - An environment difference counts only when one side is Production. Otherwise the named copy's values win.
   - It never happens while both copies are open or a transaction is running. It waits for the next launch.
   - It keeps the older id. It moves history, scripts, files, pins, favourites, open tabs, terminals, agent permissions and discovery places to it.
   - It keeps the password that signed in last. If both work, the sheet asks.
   - A toast says what happened, with Undo. Undo lasts until Jnana quits, like Undo import.
3. **A safety difference is never merged silently.** It shows the ⧉ twin markers, the Start view notice and the merge sheet. "Not now" on the notice lasts until the next launch.
4. **The sheet asks the environment question first.** One database has one environment, so the two labels are made to agree before anything else. Then it offers two equal paths:
   - **Merge into one**, with the stricter safety preset or "Choose each setting…".
   - **Keep both as variants.**
5. **Keep both** makes the environment agree. A variant that becomes Production gets "Confirm commits" switched on, which the user can change. A rename is suggested only when the name contradicts the environment, or the two names are equal.
6. **New connection and Edit connection** show "Already saved as X". "Open X" is the primary button, and "Save anyway" the secondary.
   - Editing onto another saved connection shows the same line naming the other one.
   - **Duplicate…** nudges, and saving marks the pair as kept both.
7. **A pasted connection string** that matches a saved connection selects that row instead of starting a draft.
8. **Scans and the DBeaver import** show "N already saved" and add places and scripts to the saved connection, whoever made it.
9. **Keep both is reset from the row menu's "Merge with…".** There is no Preferences reset.
10. **Agents.** An agent holding a dropped id gets the kept connection, with a note. It is not an error.
11. **Ownership.** db-owner: key rules and `same_target`. shell-owner: connections, app, scripts. explorer-owner: the Connections page, row menu, ⌘K. query-owner: pins and the tabs' retarget (see 15g; an open question below).
12. **No new shortcut, no new Preferences entry.** The sheet takes Esc (close, same as Cancel) and ↵ (the primary button), like other sheets.
13. **A TLS difference is a safety difference.** It makes the plan `Ask`, never `Auto`. A merge never silently drops TLS, and the stricter preset keeps TLS on. `same_target` reports TLS only as "differs" (see `tls_differs`), not as part of the identity.
14. **Who is "the named copy":** when both or neither copy was named by the user, the older id's values win.
15. **Stored `Origin.key` is recomputed on load**, in one migration (15a). Discovery and the dedupe checks both call `same_target`; no code compares key strings.
16. **Save anyway records the pair as kept both,** like Duplicate…, so a copy the user chose to save isn't merged at the next launch.
17. **Ownership split by `OWNERSHIP.md`:** shell-owner moves tabs, terminals and scratch (`conn_tabs.rs`); query-owner owns `pins::move_connection` (15g).

Two proposed defaults the canvas's note listed are settled as written: rule 1 (the key) and rule 2 (environment counts only when one side is Production).

## Parts and owners

Build order:
1. 15a, the key and the pure planner everything else calls.
2. 15b, the store's merge and undo.
3. 15c to 15e, which use them.
4. 15f and 15g, which are independent of each other once 15b exists.

| Part | Owner | What |
|---|---|---|
| 15a | db-owner | `found::key` case rules, public `same_target`, stored-key migration, "also found in" for a user's own profile, `History` and `Favorites` re-keying, the kept-both pair set and the merged-id aliases in the store |
| 15b | shell-owner (connections) | `ProfileStore::plan_merge`, `merge`, `undo_merge`; the twin index; the automatic merge at launch, after a scan and after an import |
| 15c | shell-owner (app) | The merge sheet, the toast, moving tabs, terminals, scripts and session records, the agents' id mapping |
| 15d | shell-owner (connections) | The dialog line for New, Edit and Duplicate; the pasted string |
| 15e | shell-owner (connections, app) | The Start view notice and count line, discovery's places, the DBeaver import line |
| 15f | explorer-owner | Twin markers on the Connections page, the row menu items, the ⌘K row action |
| 15g | query-owner | Pins re-keyed, query tabs retargeted, the scratch and drafts of the dropped connection |

## 15a: the key, the planner and the data (db-owner)

**Contract.**

```rust
// jnana_db::found
pub fn same_target(a: &ConnectionProfile, b: &ConnectionProfile) -> bool;
pub fn key(p: &ConnectionProfile) -> String;   // kept: the stored form, now case-aware
```

- `same_target` is the one comparison. Everything (Discovery, `dbeaver::plan`, the dialog, the merge planner) calls it. Nothing else compares hosts or users.
- `key` keeps its shape (`engine://user@host:port/database`) and its loopback and SSH handling, but lowercases only what the engine ignores:
  - the host always;
  - the Oracle user and service always, except a quoted user or service (a name in double quotes keeps its case);
  - MySQL and PostgreSQL users and databases never.
- A proxy user `A[B]` compares as `A[B]`, never as `A`.
- **`tls_differs(a, b) -> bool`** sits beside `same_target`. It is true when the TLS mode, the CA certificate or the client certificate and key differ. 15b reads it; it is not part of the identity.
- **Stored keys (decision 15).** `Origin.key` was written with the old rule. One migration on load recomputes it with the new `key` for every found profile, so a scan and a stored profile still meet. `Discovery::import` and `dbeaver::plan` compare with `same_target` on the candidate's profile, never the key strings, which also fixes E5 for an edited host.
- **A user's own profile learns its places.** `Origin` stays `None` for it. A new optional `also_in: Vec<SourceRef>` (with the script and history counts) records where else the connection was found, so "also in SQL Developer" shows and its scripts can be brought. Old files load without it.
- **Moving history.** `History::move_connection(from: Uuid, to: Uuid)` rewrites the `connection` column of runs, queries and kept results in one transaction. Query identity (`QueryId::of(connection, …)`) includes the connection, so the move rehashes the ids and merges rows that now collide: the newer run counts are added, the names kept.
- **Favourites.** `Favorites::move_connection(from, to)`; a table already favourited on both stays once.
- **Agent permissions.** `AgentPrefs.per_connection`: the kept id keeps its entry; the dropped id's entry is used only if the kept id has none and the user chose it in the sheet. On Production Always allow never applies (phase 14), so a moved entry is dropped when the kept connection is Production.
- **Kept-both pairs.** `Store::kept_both` is an unordered set of id pairs, saved with the profiles. `Store::forget_kept_both(a, b)` is what "Merge with…" calls.
- **Aliases.** `Store::merged_into: BTreeMap<Uuid, Uuid>` records dropped to kept. It is saved, and removed on Undo. Agent sessions, remembered tabs and anything else that holds an old id resolve through it.

**Tests.**
- Unit:
  - `same_target`: the five loopback spellings equal; `LocalHost` equals `localhost`;
  - Oracle `APP` equals `app`; PostgreSQL `App` is not `app`; MySQL database `Shop` is not `shop`;
  - `A[B]` is not `A`;
  - an SSH tunnel on `localhost` differs from a direct `localhost`; a TNS alias against its resolved host and service;
  - the password and the name don't matter; engine, port and user do; TLS doesn't change the identity, and `tls_differs` is true for a mode, CA or client certificate difference.
  - Stored keys recompute (the one migration): a profile saved with the old key matches its candidate after load.
  - `move_connection` for history: runs, kept results and named queries move; rehash collisions merge with counts added; nothing is lost.
  - Favourites move once; the pair set and aliases round-trip through the store file; an old file loads.
- Live (QA, local DBs only):
  - On PostgreSQL, MariaDB and Oracle: save the same local database as `localhost`, `127.0.0.1` and (Docker) `host.docker.internal`, connect with each, and check `same_target` agrees with a real, working sign-in.
  - Oracle `jnana` and `JNANA` sign in as one user (equal), MariaDB `Shop` against `shop` (not equal: the server decides).
  - A history file with runs under both ids merges, and the History tab shows one timeline.

## 15b: the store's merge and undo (shell-owner, connections)

**Contract.**

```rust
// ProfileStore
pub fn twins_of(&self, id: Uuid) -> Vec<Uuid>;               // same target, not kept-both
pub fn plan_merge(&self, a: Uuid, b: Uuid, open: &OpenState) -> MergePlan;
pub fn merge(&mut self, plan: MergePlan, choice: MergeChoice, cx: &mut Context<Self>) -> Option<MergeUndo>;
pub fn undo_merge(&mut self, undo: MergeUndo, cx: &mut Context<Self>);
pub fn keep_both(&mut self, a: Uuid, b: Uuid, env: EnvChoice, cx: &mut Context<Self>);

pub enum MergePlan {
    Auto { keep: Uuid, drop: Uuid, password: PasswordPick },   // nothing safety-related differs
    Ask  { keep: Uuid, drop: Uuid, differences: Vec<Difference> },
    Wait { reason: WaitReason },    // both open, or a transaction is running
}
pub enum ProfileEvent { /* … */ Merged { kept: Uuid, dropped: Uuid }, MergeUndone { kept: Uuid, dropped: Uuid } }
```

- **Keep the older id** (the smaller `created`, else the one used longest ago). The profile that has a name the user gave is "the named copy": its non-safety values (name, group, colour, row limit, timeouts, session SQL, opens-in) win. When both are named or both unnamed, the kept (older) copy's values win (decision 14).
- **Safety** is: environment (counts only when one side is Production), `read_only`, `confirm_commits`, the agent access for the connection (`per_connection` or its environment's default), and TLS (`tls_differs`: mode, CA, client certificate; decision 13). Any difference in these makes the plan `Ask`. Anything else is not safety and never asks.
- **TLS is never dropped by a merge.** The stricter preset keeps TLS on (the stricter mode, with its certificates). "Choose each setting…" lists TLS as one of the settings. Keep both leaves each copy's own TLS.
- **Password.** The one that signed in last (from Discovery's sign-in state) stays. If both sign in, the plan returns `PasswordPick::Ask` and the sheet shows the picker. If one was refused or unreachable, the working one stays and the sheet says so. If neither was tried, the kept profile's stays.
- **Merge** keeps the dropped profile and its keychain entry in the `MergeUndo` in memory until quit, so Undo restores both exactly, including the dropped password. It then calls 15a's moves and records the alias.
- **Never while open.** `Wait` when both profiles are connected, or either has a running transaction (`ConnectionRegistry::txn`), or an agent has an open request on it. The caller tries again at the next launch (or the next scan, if neither is open then).
- **When it runs.** At launch after the store loads, after a scan finishes, and after a DBeaver import. Each pass goes through `twins_of` once and merges every `Auto` pair. Several merges from one pass give one toast ("Merged 2 second copies").
- **Undo** splits the pair: both profiles, their history rows (by the ids that moved, recorded in the `MergeUndo`), scripts, pins, favourites, open tabs and terminals as they were. If the kept profile changed since (edited, deleted), Undo says so and does nothing.

**Tests.**
- Unit, headless (`gpui::TestAppContext`):
  - `plan_merge`: case (a), the unchanged "X copy", is `Auto`; case (b), found plus typed, is `Auto` with the named copy's environment; one side Production gives `Ask`; `read_only`, `confirm_commits` and agent access each give `Ask`; both open and a transaction each give `Wait`.
  - Older id kept; ties; the password pick in the four sign-in combinations.
  - `merge` then `undo_merge` is the identity for profiles, aliases, kept-both and keychain entries.
  - A pass with three twins merges once per pair and sends one event batch.
  - `keep_both` stores the pair, sets Confirm commits on a variant that becomes Production, and `twins_of` no longer lists it.
- Live (QA): create `shop` twice on local PostgreSQL (`localhost` and `127.0.0.1`), run queries through each, restart, check one connection with one history and Undo from the row menu brings both back.

## 15c: the merge sheet, the toast and moving what a connection owns (shell-owner, app)

**Contract.**
- `jnana_app::merge::open_sheet(kept: Uuid, other: Uuid, window, cx)`, a right-side sheet like the canvas (620 px, Esc closes, ↵ is the primary button).
  - From the top: what is the same (engine, database, user, in mono); the before → after tabs (the two title-bar tabs as they are, and what you get: one tab for Merge, two Production tabs for Keep both); the environment question (shown only when the two environments differ); two radio cards, only the picked one open.
  - Merge into one: the stricter safety preset is the default, tagged "Stricter"; "Choose each setting…" opens a per-setting list. The password picker shows only when both passwords sign in.
  - Keep both as variants: the environment agrees first, Confirm commits is switched on for a variant that becomes Production, and a rename is suggested only under decision 5.
  - Primary button: "Merge into {kept}" or "Keep both as variants".
  - The sheet says, before the button is pressed, which tabs move and turn read only, and which password stays (rule 6 of the canvas).
- **The toast** after an automatic merge: "Merged a second copy of {name}", the dropped copy's description, and Undo. The same Undo stays on the kept connection's row menu until quit.
- **Moving what is open** (the app side of 15b's `merge`):
  - Query, file, table, history and terminal tabs of the dropped id are retargeted to the kept id in place, keeping order and the front tab. A tab on a connection the user has open keeps its state. The tab strip then shows one connection.
  - `session.txt` records and remembered drafts are rewritten through the alias map at load, so a record saved before the merge still finds its connection.
  - Script folders (`ScriptSettings.folders`) of the dropped id are added to the kept id's. The scratch file of the dropped id is kept as a draft tab ("Scratch (from {name})") when it isn't empty.
  - A tab that turns read only (the kept copy is stricter) says so in its banner the first time.
- **Agents (decision 10).**
  - `sessions.json` ids, holds, terminal handles and `per_connection` entries resolve through `merged_into` at load and on use.
  - An agent that sends the dropped id to any tool gets the kept connection's answer with `"connection_merged": { "was": "<dropped id>", "now": "<kept id>", "note": "…" }`. It isn't an error and carries no hint to retry.
  - `list_connections` lists the kept connection only. A hold the agent had on the dropped id moves to the kept id. If another agent holds the kept id, the merge waits (`Wait`).

**Tests.**
- Unit (app): the sheet's model: the environment question only when the labels differ; the "Stricter" default per field; the password picker only when both work; the before → after tabs for each path.
  - `connection_merged` on every tool that takes a connection (`open_terminal`, `list_tabs`, `run`, `describe`, `check`, resources).
  - `sessions.json` and `session.txt` written before a merge load correctly after it.
- UI (headless):
  - Open a query tab, a file tab, a terminal and a history tab on the dropped connection. Merge. The tabs are on the kept connection, in the same order, the front tab in front, the terminal's blocks kept.
  - Esc closes the sheet and changes nothing; ↵ merges. Keep both leaves both connections and the right environments.
  - The toast shows after an automatic merge. Undo restores both profiles and their tabs.
  - A read-only merge says so in the tab banner.
- Live (QA): with a real agent (`claude -p`, only the jnana tools) holding the dropped id on local PostgreSQL, merge, then call `run` with the old id. It runs on the kept connection and the answer carries `connection_merged`.

## 15d: the dialog line (shell-owner, connections)

**Contract.** In `dialog/` (New, Edit, Duplicate):
- When host, port, database or service and user (and engine) match a saved connection by `same_target`, the footer shows a line: "Already saved as {name}." and "{detail}", with the ⧉ glyph. Oracle adds "(Oracle users ignore case)" when case alone made the match.
  - **New connection:** "Open {name}" (primary), "Save anyway", Cancel.
  - **Edit connection:** the line names the other connection ("Same database and user as {name}."), buttons "Open it" and "Save anyway". A connection that matches itself is never shown.
  - **Duplicate…:** the footer nudge "Same database and user as {name}. Change the environment, safety or user to make it a variant; Jnana won't offer to merge the two." Buttons stay Test only, Cancel and Save. Saving an unchanged duplicate records the pair as kept both (so there is no notice). Saving it changed to a different target changes nothing.
  - "Open {name}" opens the saved connection (as Connect does, and reopens its tabs) and closes the dialog without saving.
- The check runs on every field change, debounced like the dialog's other checks, with no I/O.
- **Start view paste.** A pasted connection string that matches a saved connection selects that row instead of opening a draft. The URL parser is the dialog's (`url.rs`); only the match is new.

**Tests.**
- Unit: the line's text for each case; Oracle's case note; the line never names the connection being edited; Duplicate unchanged stores the pair, Duplicate with a different user doesn't.
- UI (headless): New connection with `app@localhost:1521/FREEPDB1` shows the line and the two buttons, in that order. Save anyway saves a second copy and records the pair as kept both, so the automatic merge doesn't undo the user's explicit choice at the next launch (decision 16).
  - Paste of a matching URL selects the row.
- Live: none beyond 15a's; this part has no database traffic.

## 15e: scans and imports (shell-owner, connections and app)

**Contract.**
- **Start view after a scan:** the count reads "3 found · 1 already saved". A found copy of a saved connection adds its place to it ("Already saved · also in SQL Developer") and adds no row. For a connection the user made, the place goes to `also_in` (15a).
- **Discovery::import** now calls `same_target` and adds places and scripts to the saved connection, whoever made it. The forgotten and "Not now" behaviour is unchanged.
- **Import from DBeaver, step 2:** the header reads "4 connections · 2 already saved". Saved ones are unticked and their scripts still come. A saved one whose safety differs says so in ochre: "Same database and user as Ledger, which is Production. Its script goes to Ledger; compare the two after import." The footer reads "2 selected · 2 already saved, their scripts come along".
- **The Start view notice** "Same database saved twice: {A} and {B} sign in to {db} as {user}." appears when a pair has a safety difference (`MergePlan::Ask`) and isn't kept both. Compare… opens the sheet. × hides it until the next launch. One line per Start view: with several pairs, the first, then "and N more".
- **The scan and the import** end by running the automatic merge pass of 15b.

**Tests.**
- Unit: the counts for each mix; the place of a user's own profile lands in `also_in`; an edited host still matches (E5); a DBeaver connection with different safety gets the ochre line and its scripts go to the saved one.
- UI (headless): the Start view after a scan with one found, one saved and one new; the notice appears, Compare… opens the sheet, × hides it, and it is back after a restart.
- Live (QA): a DBeaver workspace fixture (`docs/testing`) with `Shop MariaDB`, `Warehouse`, `Ledger` and `ledger-dev` imports as the canvas shows, against local MariaDB.

## 15f: the Connections page, the row menu and ⌘K (explorer-owner)

**Contract.**
- **Twin marker ⧉** at the right end of both rows of a pair that has a safety difference and isn't kept both. Hover: "Same as {other}: same database and user". It uses the accent colour (a token) and is on the row only, with no card in the list.
- **Row menu**, on a connection that has a twin (kept-both pairs included):
  - a first line "⧉ Same as {other}: same database and user";
  - "Merge with {other}…" opens the sheet (15c); on a kept-both pair it is how the user changes their mind. Merging a kept-both pair removes the pair record;
  - "Undo merge" after the toast is gone, on the kept connection, until quit.
- **⌘K:** a connection with a twin gets "Merge with {other}…" as a row action. A kept-both pair still shows it. No other palette change.
- **Start view** rows and the Connections page share the marker, so the same pair shows it in both.
- The marker uses `ProfileStore::twins_of` and listens for `ProfileEvent::Merged`, `MergeUndone` and `Changed`.

**Tests.**
- Unit (explorer): the marker and the menu only for a twin with a safety difference; the menu on a kept-both pair; no "Undo merge" once the store has no undo.
- UI (headless): the marker on both rows, the hover text, the menu order from the canvas (note, Merge, separator, Connect…), ⌘K's row action opens the sheet, and a merge removes both markers and the row.
- Live: none.

## 15g: pins, query tabs and the scratch (query-owner)

**Contract.** The app calls these from 15c's move.
- `pins::move_connection(from: Uuid, to: Uuid)`: pin keys embed the connection (`pin_key`), so every key of the dropped id is rewritten under the kept id. A pin that exists on both stays once.
- `QueryTab::set_connection` (existing) is called by the app for each tab of the dropped id. It keeps the editor text, the cursor, the results and the running state; a tab that is running stays on the dropped connection until it ends, then moves (the merge waits for it anyway, because a running statement means an open session).
- The drafts and the scratch file of the dropped id are handed to the app as "Scratch (from {name})" drafts (15c). The kept connection's own scratch is never overwritten.
- If this belongs to shell-owner under OWNERSHIP.md (the tabs live in `app/src/conn_tabs.rs`), the app part is shell-owner's and only `pins::move_connection` is query-owner's. Please confirm.

**Tests.**
- Unit: `move_connection` for pins (rewritten, deduplicated, other connections untouched); a tab keeps its text and results after `set_connection`; the pin keys are stable across a restart.
- UI (headless): pin a column, merge, the pin is on the kept connection's result; the scratch text of the dropped connection is in its own draft tab.
- Live: none beyond 15c.

## Entry points

The canvas's entry-points board (board 5) lists every place. Nothing new is bound to a key and nothing clashes (⌘K, ⌘N and the existing shortcuts are untouched). Three rows on the board changed with the decisions: the Preferences row is gone (decision 9) and the paste row and the first-run row are settled (decisions 7 and 8).

| Where | What it opens | Status |
|---|---|---|
| Launch, after a scan, after an import | The automatic merge of safe twins, then the toast "Merged a second copy of {name}" with Undo. Never while both copies are open | New |
| Toast › Undo | Splits them back: both profiles, history, scripts, pins and tabs as before | New |
| Kept connection's row menu › Undo merge | The same Undo after the toast is gone, until quit | New |
| Connections page › ⧉ on both twin rows | Hover "Same as {other}: same database and user". The row menu starts with the same line and "Merge with {other}…" | New |
| Start view › "Same database saved twice" › Compare… | The sheet. × hides the line until the next launch; twin rows also say "⧉ Same as {other}" | New |
| Row menu, Start view row actions, ⌘K › a connection › "Merge with {other}…" | The sheet. Shown on a connection that has a twin, kept-both pairs included | New |
| New connection (⌘N, title bar +, Start view, ⌘K) | A matching saved one: "Already saved as {name}.", "Open {name}" (primary), "Save anyway" | New |
| Edit connection… onto another saved one | The same line, naming the other: "Open it", "Save anyway" | New |
| Duplicate… (tab menu, Connections page, Start view, ⌘K) | The nudge. Saving remembers the pair as kept both | Changes |
| Start view › paste a connection string | A match selects that row | Changes |
| Start view › Scan again | "3 found · 1 already saved"; a found copy of a saved one adds its place, no new row | Changes |
| Import from DBeaver › step 2 | "4 connections · 2 already saved", saved ones unticked, scripts still come; different safety in ochre | Changes |
| Agents (MCP `list_connections` and every tool taking a connection) | One connection after a merge; an agent with the dropped id gets the kept one and `connection_merged` | Changes |
| Shortcuts | None added. The sheet takes Esc and ↵ | Unchanged |

## Tests

Unit and headless tests are written with the code and run together in the QA phase, as phase 14 did. The live tests use the local Docker databases only (Postgres `shop`, MariaDB `shop`, Oracle Free `FREEPDB1`), never stage.

- **db:** `same_target` and `key` rules, the stored-key recompute, history and favourites moves, the pair set and aliases in the store file, and loading an old file.
- **connections:** `plan_merge` for every case, `merge` and `undo_merge` as an identity, the pass at launch, scan and import, `keep_both`, the dialog line and the pasted string.
- **app:** the sheet model, the toast, tabs and terminals retargeted, `session.txt` and `sessions.json` through the aliases, `connection_merged` on every tool that takes a connection, the DBeaver plan lines.
- **explorer and query:** the markers and menus, ⌘K, pins and tab retarget.
- **app UI (headless):** one pass over each canvas board: the toast (board 1), the marker, hover and Start view line (2a), the sheet with Merge (2b) and Keep both (2c), light and dark, the import lines (4), the dialog (3) and Duplicate (3b).
- **Acceptance (live):** on local PostgreSQL, save `shop` as `localhost` and as `127.0.0.1`, run a few queries through each with a tab and a pin on each. A fresh agent (`claude -p`) holds the second. Restart Jnana: the pair merges by itself, one history, the pin and tabs on the kept connection, the agent's next call answers with `connection_merged`. Undo brings both back. Then mark one Production and the other Local: nothing merges silently, the marker and notice show, the sheet asks the environment first, and Keep both leaves two Production variants with Confirm commits on. Repeat the first step on MariaDB and Oracle (`JNANA` against `jnana`).

## Docs

`docs/AGENTS.md`: `list_connections` after a merge and the `connection_merged` note. `docs/HLD.html`: the connection model (same target, the key, merge and its undo, kept-both and aliases in the persistence table, the safety rule that Production on one side asks). Both are updated in the same branch as the code. `docs/DESIGN.md` is not touched.

## Status

Built on branch `phase15/connection-dedupe` (10 Dec 2026; code committed through fead970). The canvas (version 6) and the decisions above were given on 9 Dec. Tests: the full workspace suite passed, 2179 passed and 0 failed, at fdba543 (10 Dec, 11:40Z), and the live database tests passed earlier (35 + 4, 09:41Z). QA rounds 1 to 3 passed on screen; the last on-screen round is paused at the user's request (see QA rounds).

No open questions. The design agent updates the canvas's entry-points board to match decisions 7 to 9: the Preferences "Ask again" row goes, and the "To confirm" tags on the paste and first-run rows are settled.

### Tracker

| Part | Owner | State | Commits |
|---|---|---|---|
| 15a | db-owner | Built and tested | 0831bfe, 47a315c |
| 15b | shell-owner | Built and tested | b3698c4 |
| 15c | shell-owner | Built and tested | f40e7e6, 273e517 |
| 15d | shell-owner | Built and tested | b3698c4 |
| 15e | shell-owner | Built and tested | 273e517 |
| 15f | explorer-owner | Built and tested | 273e517 |
| 15g | query-owner | Built and tested | 8f371e3, cd51a87 |
| 15h (added) | shell-owner, terminal | Built; unit and app tests pass, not yet checked on screen: the terminal's not-connected states and the agent's `reconnect` (see below) | fead970 (the first version, 63f2efc, is replaced) |
| Docs | docs | Done (10 Dec): AGENTS.md (`connection_merged`, Reconnecting), HLD.html (D18, D17, D12, safety model, persistence) | d5f6710, then this update |
| QA | qa | Rounds 1 to 3 passed on screen (D1 to D9, D-A to D-J, and board 4's import matched the canvas); the last on-screen round (import a11y panic fix, Scan again disabled, import wraps, merge copy, the not-connected terminal) is paused at the user's request | see below |

### 15h: the terminal not connected, and the agent reconnects (added 10 Dec)

Not in the original plan. The canvas "terminal not connected" (`docs/prototype/terminal-offline/`) was approved by the project owner on 10 Dec, with the instruction that Claude Code should be able to reconnect by itself. Code: `crates/terminal/src/tab/offline.rs`, `crates/app/src/agents/reconnect.rs`, `run` in `agents/tools.rs`. The behaviour is in HLD D12 ("When it isn't connected", "Agents reconnect in plain sight") and AGENTS.md ("Reconnecting").

- **The terminal.** A terminal whose own connection isn't open shows a muted "Not connected" prompt with the one or two actions that fix it. States, in the sidebar's words: Password refused (Enter password… and Try again), Not answering (Try again), Couldn't connect, and Waiting for Connect (Production; not a failure). Focus retries only when the server wasn't answering; ↵ keeps the SQL and says why; a failure stays above as muted history, then a green "Connected" line.
- **The agent.** `reconnect { why, terminal?, connection? }` and `run` first: 3 attempts per call, 2 s then 5 s apart, then `retry_after` +30 s. A refused password is never retried until the saved password changed; the agent never sees or enters one. Strip with Stop, pill "Reconnecting… N of 3 · Claude Code", a line per attempt, the status bar, and an Activity entry with the exact answer.
- **Replaces** the first version, a "Not connected · Reconnect" prompt (63f2efc).

### QA rounds (10 Dec)

Rounds 1 to 3 (items 1 to 3) passed on screen: D1 to D9, D-A to D-J, and board 4's import matched the canvas. Round 4 is the last on-screen round; it is paused at the user's request, and its fixes (item 4) are not yet checked on screen, nor is 15h. The lists are from the commit messages.

1. **First QA** (4f6598f, 8f168a3, 266aa8a, 85008e1, 95913d8, e4cc161): Compare… and Merge with… open the sheet after the Workspace update (no re-entrancy panic); Undo works after the kept connection is used (and says when it can't), and records kept both; the dropped copy's remembered tabs come back; Save anyway keeps apart from every twin; the toast names each copy and sits clear of the header; the Start view shows the twin note and environment; a profile is "named" only with a non-empty name, and an empty name, group, colour or password never wins a merge; passwords entered in the prompt or Edit are kept (keychain box ticked by default), delete and merge forget the dropped id's keychain entries and Undo restores them; keychain writes re-read the vault so an older copy (the `--mcp` relay) can't erase a newer password.
2. **Recheck** (b4a0ce3): every answer for a merged-away id carries `connection_merged`, refusals too, and holds follow merges; the merge toast goes when its merge is undone; a failed terminal answers "not connected"; `JNANA_DBEAVER_DATA` for automation builds.
3. **15f, D to G** (2780708): the row menu and ⌘K list every twin ("Same as A and N more"), with one Merge with… per twin.
4. **Final** (f748209, 63f2efc): unique import row ids, Scan again honours `JNANA_NO_DISCOVERY` and the DBeaver fixture, the first answer through a moved handle carries `connection_merged`, merge sheet copy and the Stricter tag, the Duplicate footer.

Also fixed along the way: flaky highlighter tests (373da10, 64f2477, ab3c670) and test isolation (e7148b0, 4ba3594, fdba543).

### Built differently from the plan

- **Where the links live.** The kept-both pairs and the merge aliases are not saved with the profiles (15a said so). They are in their own file, `connection-links.json`, beside `connections.json`, which stays a plain list so an older Jnana still reads it (`ConnectionLinks` in `db/src/store.rs`, held by the `ProfileStore`).
- **History's move takes the engine.** `History::move_connection(from, to, engine)`, because query identity is rehashed per engine; `QueryKey::moved` is public for retargeting a history tab (47a315c, cd51a87).
- **Tabs retarget with `move_connection`.** The plan had the app call the existing `QueryTab::set_connection`. Query, terminal and history tabs each got a `move_connection(from, to)` (`QueryTab`, `TerminalTab`, `HistoryTab`) that keeps text, cursor, results, blocks and input, and waits for a running run or an open question.
- **Save anyway on Edit is the primary button.** On New connection "Open it" is primary and "Save anyway" secondary, as planned. On Edit connection "Save anyway" is the primary button and "Open it" the secondary.
- **No Name or Group pickers in the merge sheet.** The sheet asks the environment, the safety settings and the password only; the merged profile takes the named copy's name, group and other non-safety values (decision 14).
- **The ⧉ in the kit's menu is not in the accent colour.** The row marker is; the glyph in the kit's menu uses the menu's own colour.
