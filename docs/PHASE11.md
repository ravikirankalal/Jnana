# Phase 11: connections, found on this computer

Phase 11 changes how a connection gets into Jnana. Jnana looks for databases on the computer, imports what it finds (and DBeaver's scripts and statements), lists connections in groups on a Connections page, says plainly when a server isn't answering, and shows each database's own mark. The contracts are in `docs/OWNERSHIP.md`: "Phase 11b", "Phase 11d", "Phase 11f", "11f amendment: Not answering" and "11f amendment: Database marks".

Branch `phase11/connections`.

Design: the connections canvas, https://claude.ai/artifact/XFeeUgMctYhXa7hYv5znj4 (boards also in `docs/prototype/phase9/`). Copy on the boards is the copy in the app.

## Parts

OWNERSHIP.md has contracts for 11b, 11d and 11f only; 11a, 11c and 11e are summarised from the history and the contracts (check them when you review).

| Part | What it is |
|---|---|
| 11a | One connection dialog for New and Edit (connection, SSH, TLS, session pages, the sign-in strip), drawn first on the canvas with every entry point |
| 11b | The scanner (`jnana_db::found`, 17 places), `Discovery`, one start view for first run and later (first run scans by itself), the + dropdown with statuses, live scan and import |
| 11c | DBeaver reader: locate, data-sources, credentials, scripts; spike on DBeaver's own query history (an H2 file, not readable). Later: every reader checked against real-world client files (`crates/db/tests/fixtures/clients/`) |
| 11d | Import from DBeaver (a fallback), imported scripts and statements in History, Often used tables |
| 11e | QA against every board with servers running and stopped, the batched test suites, this document, the HLD, the pull request |
| 11f | The Connections page, groups, Opens in, no source labels, Not answering, database marks, QA fixes |

## What it adds

### 11b: found connections

1. **The scanner.** `jnana_db::found` reads 17 places on Linux (an 18th, "TablePlus, Navicat, HeidiSQL, Postico, Sequel Ace", is listed only where one of them is installed; it is never read). It reads only, writes nothing outside Jnana's own files, and sends nothing off the computer except the read-only sign-in try to the database's own host. Places, in board order:
   - SQL clients: DBeaver; DataGrip and the JetBrains IDEs; pgAdmin 4; MySQL Workbench; Oracle SQL Developer; Beekeeper Studio, DbVisualizer, SQuirreL; VS Code (SQLTools, Microsoft's PostgreSQL extension, project `.vscode` folders) and Azure Data Studio.
   - Command line: psql and pgcli; mysql, mariadb and mycli; sqlplus and SQLcl; usql.
   - Your files: shell history and project folders (both switchable), environment.
   - Running here: Docker and Podman, Ports, SSH.
2. **Sign-in try.** `found::try_sign_in` connects read only with a 5 s limit, runs only the handshake and a version query, and disconnects. Four at a time.
3. **`Discovery`** (`jnana_connections`): owns scanning, the saved scan state and sign-in results. First launch scans by itself; later only on Scan again. Each connection found is saved at once, merged by key into a found profile, never over one the user made or edited. A connection the user deleted is remembered (`forget`) and not brought back.
4. **One start view** (no connection tab open), the palette's **Connections** scope (prefix `+`) and the status bar's scan progress. ⌘N and the + after the tabs open the palette at Connections; ⌘N again opens New connection.

### 11d: import from DBeaver

5. **Auto-import.** When the scan reads DBeaver, its connections, scripts and statements come in once per key.
6. **The import dialog is a fallback.** It opens only when the scan could not read DBeaver (workspace not found, or found but unreadable). Four pages: Find (only when no workspace is found), then 1 to 3. Doors: the start view's "Find DBeaver…", the Where Jnana looks row, and the palette action, all hidden when the scan read DBeaver. "Undo import" removes the profiles, copied files and imported statements until Jnana quits.
7. **Imported statements** are known queries with no run (`History::import_statements`, `remove_imported`). Same text on one connection is one query. Imported statements are not run rows (see Persistence below).
8. **Often used** tables in the sidebar (`often_used_tables(conn, 90, 5)`, header "uses, 90 days") and first in editor completion ("table · often used").

### 11f: the Connections page and what follows

9. **Imported and found connections are plain Jnana connections.** Where one came from shows only while importing (the scan's places column, "just found", the status bar, Where Jnana looks, the import pages). `origin` stays in the profile for decisions only (merge, skip deleted, offer another saved password) and is never shown. History says "Not run yet", not "From DBeaver".
10. **The Connections page** (`ConnPage`), ⌘⇧O: toolbar (New connection, New group, Look for databases), filter, an Open section in tab order, then every connection by group with the open dot. Enter or click switches to the open tab or connects in a new tab, never a second tab. Drag onto a group, F2 rename, ← → fold. The side panel rail lists Connections first.
11. **Groups.** `group` on a profile ("Shop", "prod/finance"; `/` nests). DBeaver's folders become groups. `ProfileStore` has `set_group`, `groups`, `rename_group`, `ungroup`, `delete_group`, `delete`, `is_folded`/`set_folded`. Groups and folds are kept in `groups.txt`. The palette scope lists connections by group; ⌘K "Move to group…".
12. **Opens in.** `opens_in` is the schema a session opens in: first in the PostgreSQL `search_path`, Oracle `ALTER SESSION SET CURRENT_SCHEMA`; MySQL and MariaDB ignore it. Set it in Edit connection (Database), or by right-clicking a schema ("Open <connection> in <schema>"), or "Make this the default" in a query tab's location menu. The Database page starts on that schema, marked "opens here".
13. **Not answering.** A reachability check is a plain TCP connect to the saved host and port (the first SSH host for tunnelled profiles), 2 s, all profiles in parallel, never a sign-in. It runs at launch, on Scan again (the palette's ⌘R) and on Check again, never on a timer. Shown in ochre (red stays for a refused password): a row status, a summary line on the start view with Check again, an ochre dot on the connection tab instead of the red ×, one line in the status bar ("<conn> isn't answering. Tried at HH:MM."), and the Database sidebar's failure panel (Try again, Edit connection…). Connect errors no longer end in "(os error N)": "Connection refused".
14. **Password prompt.** A connection that keeps no password (Ask each time, or a found one whose place had none) asks when you open it and opens its tab once there is one. A found or imported profile with no password gets Ask each time. The prompt can save to the keychain.
15. **Relaunch shows the start view.** Jnana does not reopen connections.
16. **Database marks** instead of two-letter glyphs, wherever a connection is named: start view, Connections page, palette, New connection cards, connection tabs, Database sidebar header, status bar, + dropdown. Muted; foreground when open or selected; no brand colours. `ConnectionProfile::mark()` gives `EngineMark`; MariaDB shows its sea lion once known (`server_flavor`, set from the server version on connect, DBeaver's driver id, or the port check's greeting), until then a MySQL-family connection shows the dolphin. Sources: Simple Icons 13.21.0 (CC0: PostgreSQL, MariaDB, Oracle) and Devicon 2.16.0 (MIT: the MySQL dolphin). Sources, licences and the changes made are in `crates/ui/assets/icons/engines/NOTICE.md`; the logos remain their owners' trademarks.
17. **QA fixes** (QA #1 to #13 in the 11f contract): Open with no password asks; a saved password updates the status; Find DBeaver… opens at once (window refresh, QA #4); long paths are middle-ellipsized; "Connection only" explained on the import page; MariaDB shown once known; "Where Jnana looks…" styled as a link.

## Profile fields added

| Field | Since | Meaning |
|---|---|---|
| `origin` | 11b | Where it was found and when, last sign-in, script and statement counts. Backend only; never shown |
| `last_used` | 11d | Set when the user opens it (`touch`, not on a background connect); saved connections list last used first |
| `group` | 11f | The group path |
| `opens_in` | 11f | The schema a session opens in |
| `server_flavor` | 11f | `MySql` or `MariaDb`, once known; only picks the mark |

All are serde defaults, skipped when empty, so old stores load.

## Persistence

| What | Where |
|---|---|
| `discovery.txt` (config folder) | Lines: `scanned_once`, `no_shell_history`, `no_project_folders`, `dbeaver_unread`, `finished_at <secs>`, `place <id> <found> [note]`, `forget <key>`, `brought <key>` |
| `groups.txt` (config folder) | Lines: `group <path>` (so empty groups last) and `folded <path>` |
| `history.db` | Schema 3: `queries` gains `imported_from`, `imported_path`, `imported_line`, `imported_at`. An imported statement is a query row with `run_count` 0 and never a run row. The `runs_delete` trigger keeps an imported query when its last run goes |

## Entry points and shortcuts

| Where | Opens |
|---|---|
| ⌘⇧O (`ShowConnectionsView`), the side panel's Connections | The Connections page |
| ⌘N, the + after the tabs, the status bar's scan progress | The palette at Connections (⌘N again: New connection) |
| ⌘R in the palette's Connections scope | Scan again (also checks which servers answer) |
| Palette actions "Scan for databases" and "Import from DBeaver…" | The scan; the import dialog (only when the scan couldn't read DBeaver) |
| Start view: Find DBeaver…, Check again, Connect anyway | The import dialog (same condition); the reachability check; connect despite Not answering |
| Where Jnana looks… (start view, page footer, palette strip) | The list of places with what each found, and the two switches |
| Connections page row menu, palette ⌘K | Check again, Move to group…, Edit, Duplicate, Copy connection string, Forget |

The import door lives in `crates/connections/src/doors.rs`: the app registers `Import from DBeaver…` there at startup, because the dialog needs Scripts and History, which depend on the connections crate.

## Code layout

| Where | What |
|---|---|
| `crates/db/src/found/` | `mod.rs` (places, key), `readers/` (`gui`, `cli`, `files`, `local`, `util`), `scan.rs`, `signin.rs`, `reach.rs`, `fixtures.rs` and `tests.rs` |
| `crates/db/src/import/dbeaver/` | plan, folders to groups, default schema, statements |
| `crates/db/src/history/` | imported statements, often used tables, schema 3 |
| `crates/db/tests/fixtures/clients/` | sanitized real-world settings files, one folder per client, each with a README |
| `crates/connections/src/discovery.rs`, `profiles.rs`, `doors.rs`, `password_prompt.rs`, `start_view.rs`, `places.rs` | Discovery and state files, the profile store with groups, the doors, the prompt, the start view |
| `crates/explorer`, `crates/app/src/palette*` | the Connections page, the Connections scope, the failure panel |
| `crates/ui/assets/icons/engines/` | the marks and NOTICE.md |

## Tests

Test status (6 Dec 2026, batched run through the build service): all green.

| Suite | Passed |
|---|---|
| db (unit) | 435 |
| live (Postgres, MariaDB, Oracle) | 30 |
| app: lib 146, main 2, `tests/all.rs` 129, `first_run` 1, `start_view` 6, `startup_restore` 1 | 285 |
| connections | 70 (1 manual, below) |
| query | 155 |
| history | 44 |
| explorer | 39 |
| scripts | 33 |
| terminal | 54 |
| ui | 27 |
| activity | 8 |

The app tests run as four binaries: `tests/all.rs` holds every module that shares the fixture; `first_run`, `start_view` and `startup_restore` stay apart because they change the shared profile, profiles or environment. Every test setup sets `JNANA_NO_DISCOVERY=1`, so no scan runs (it would save the local test databases into the shared settings, and it runs on worker threads).

Manual for now: Copy on the Oracle read-only advice (`oracle_read_only_shows_the_read_only_user_advice`, ignored). The headless click on Copy inside the scrolled dialog does not reach the button; check it by hand.

Written with the code: every reader runs on its fixtures (`crates/db/src/found/fixtures.rs`); the fixtures follow the rules in `crates/db/tests/fixtures/clients/README.md` (sanitized, structure kept, licence noted per folder).

## Backlog

- **Another saved password.** "Jnana has another saved password for it: Try it" needs the db side to keep alternative passwords.
- **Reordering within a group.** Not possible: `ProfileStore` has no reorder API.
- **Rename by a slow second click.** Not built (F2 and the menu rename).
- **pgAdmin `servers.json`.** Not read; only `pgadmin4.db`. Its fields map one to one onto the `server` and `servergroup` columns (`Name`, `Group`, `Host`, `Port`, `MaintenanceDB`, `Username`, `SSLMode`, `UseSSHTunnel`, `TunnelHost`). 4,300 public samples, mostly next to docker-compose files.
- **DBeaver 5 and older.** They wrote `.dbeaver-data-sources.xml`, which Jnana doesn't read (58 public samples, all 2015 to 2018).
- **DbVisualizer folders.** They are `<Folder>` elements under `<Objects>`; no real sample used them, and Jnana doesn't read them.
- **pgcli and mycli aliases.** An alias name with `_` is turned into `-` (bug).
- **Readers for TablePlus, Navicat, HeidiSQL, Postico and Sequel Ace.** Listed as places only. Their formats (plists, the Windows registry, encrypted stores) are not read yet. Notes live with the fixtures in `crates/db/tests/fixtures/clients/README.md` and the client folders beside it (`beekeeper`, `datagrip`, `dbeaver`, `dbvisualizer`, `libpq`, `mycli`, `mysql`, `mysql-workbench`, `oracle`, `pgadmin`, `pgcli`, `sql-developer`, `squirrel`, `usql`, `vscode`, `azure-data-studio`).
- **Scripts and history import for clients other than DBeaver.** DataGrip is next.
- **QA #4 is unconfirmed.** The window refresh in `doors::open_import_dbeaver` should make Find DBeaver… draw at once; not confirmed in the app.
- **Oracle advice Copy test.** Make the headless click on Copy in the scrolled connection dialog work, then un-ignore the test.
- **QA #5.** Native file pickers can't be tested under Xvfb.
