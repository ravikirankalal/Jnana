# Tickets

Small, single-deliverable work items. One ticket per agent at a time; the
orchestrator hands out the next one when the report comes in.

Ticket rules: one deliverable, ~5–10 minutes, one build request
(`touch .build/queue/<owner>`), report in ≤ 10 lines (done / verified / blocker).

| # | Owner | Ticket | Status |
|---|---|---|---|
| S1 | shell | Host real `QueryTab`, `ActivityView`, `Explorer` in the shell (replace stubs); re-export `jnana_db::SchemaSnapshot` | done (re-export in progress) |
| S2 | shell | Full binary + first run against Postgres under Xvfb, 1 screenshot | done: docs/archive/screenshots/early/s2-first-run.png |
| S3 | explorer | ⌘K palette lists tables from `Connections::schema` + commands (`crates/app/src/palette.rs` moved to explorer-owner) | done (compiled) |
| S4 | shell | Preferences (⌘; ⌘,) persists via `jnana_db::Store` | in progress |
| S5 | shell | Status bar: version, db, user, pid, transaction state, Ln/Col | done (seen in app) |
| S6 | shell | Short server version + tooltip; screenshots of dark theme, palette, connect dialog | queued |
| D1 | db | `SchemaSnapshot` type | done |
| D2 | db | Oracle cancel: break marker unsupported by server; ALTER SYSTEM path only, documented | done |
| D3 | db | `run_streaming` with `StreamEvent` chunks (first rows ~1.5 ms) | done |
| D4 | db | `is_alive()` | done |
| D5 | db | 100k-row timing per engine (PG 477 ms, MySQL 452 ms, Oracle 1.20 s; first rows 1.5–4.7 ms) | done |
| D6 | db | `Preferences`: `show_internal_activity`, `confirm_unbounded_writes` | done |
| Q1 | query | Export… CSV | done (compiled) |
| Q2 | query | Export… JSON + SQL INSERT; snapshot copy off the UI thread | done (compiled) |
| Q3 | query | SQL completions from schema + keywords | in progress |
| Q4 | query | Streaming: append chunks, live receipt (after D3) | queued |
| Q5 | query | Highlight executed statement; selectable Messages | queued |
| Q6 | query | Sort icon only on the sorted column (hover for sortable) | queued |
| E1 | explorer | `init(cx)` + key bindings moved there | done |
| E2 | explorer | Double-click previews without toggling; Enter toggles schema | done (compiled) |
| E3 | explorer | Use `jnana_db::SchemaSnapshot` | done |
| E4 | explorer | `palette::init(cx)` for the OpenAndRun binding | done (shell wires call) |
| E5 | explorer | Palette: own filtering, cap 200 items, 20k-table test | done (compiled) |
| E6 | explorer | Fix startup panic: `secondary-` keys via `jnana_ui::actions::key_binding` | done |

## Milestone M1: create `main`

Approved by the user: when the app runs end to end, create `main` from a clean
building point and open a pull request from the session branch into it.

Gate (all must hold):
- S2 done: the real app launches against Postgres and shows a result grid (screenshot, archived in `docs/archive/screenshots/early/`).
- Build service: `cargo check --workspace --all-targets` ok with 0 errors; `tests=ok`.
- WIP commits squashed into a few readable commits before the PR.

## Release R1: v0.1.0-alpha.1 (macOS)

Requested by the user. `.github/workflows/release-macos.yml` builds arm64 and
x86_64 `.app` bundles on GitHub's macOS runners and publishes a pre-release
when a `v*` tag is pushed. Procedure: release freeze → build service `full`
ok on the frozen tree → commit → tag that commit → watch the workflow.

### R1 status
- Built from `c6e0486` by workflow run 1 (manual dispatch with publish=true; tag pushes from the agent session are refused by policy).

## Next tickets (after release freeze)
| # | Owner | Ticket | Status |
|---|---|---|---|
| S7 | shell | Prefs nav, shortcut list, connect dialog defaults, D6 prefs wired | done (verified in app) |
| S8 | shell | Password storage hint + saved-password state | done (verified in app) |
| Q9 | query | Confirm UPDATE/DELETE without WHERE (AlertDialog) + close popup when any overlay opens | queued |
| Q8 | query | Make the workspace unit-test batch green for query/activity | in progress |
| E7 | explorer | Explorer + palette unit tests green (6 + 3) | done |
| E8 | explorer | Verify sidebar + palette in the running app; fixes: column-type truncation, palette shortcut lookup | done |
| E9 | explorer | MySQL + Oracle in the running app | in progress |
| D10 | db | `fmt::estimate(0)` → "0" | done |
| D11 | db | `Connection::explain(sql, analyze) -> Plan` per engine, with analyze safety | done (live green) |
| D15 | db | `reconnect()` + `SessionLost` error kind, no auto-retry | done (live green) |
| Q12 | query | SessionLost → "Reconnect" / "Reconnect and run again" | done (verified in app) |
| S13 | shell | Status bar from `server_info()`; "Connection lost" + `Connections::reconnect` | done (verified in app) |
| S9 | shell | History wired + ⌘Y History dialog | done (verified in app) |
| S11 | shell | Wrap test result; D13 parser swap; Preferences → About | done (verified in app) |
| S12 | shell | Explain / Explain analyze… controls + actions | done (verified in app) |
| D7 | db | `crates/db/README.md` | done |
| D8 | db | Passwords in the OS keychain via `keyring` (file fallback, migration) | done (alpha.2) |
| D9 | db | Persistent query history (`history.jsonl`, cap 5k, recent/search, auto-record hook) | done |
| O1 | orchestrator | Repo-wide toolchain 1.97.0 → 1.98.1 | done (rebuilding cache) |
| D12 | db | Oracle views missing (vendor patch 8) + seed gathers stats; connect regression fixed | done (live green) |
| E10 | explorer | Auto-refresh schema after successful DDL | done (verified in app) |
| E11 | explorer | Stale-mark inactive connections; D14 matching; palette "Query history…" | done |
| E12 | explorer | Verify palette history, DDL refresh, Oracle view + estimates in app | done (verified in app) |
| E13 | explorer | Tooltips; palette Explain via dispatch_to_tab | done (verified in app) |
| E14 | explorer | "Connection lost" + Reconnect on explorer rows | done (verified in app) |
| D14 | db | `ActivityEntry.connection_id` + `seq`, `ActivityLog::since(seq)` | done |
| D13 | db | `ConnectionProfile::from_url / from_url_for / to_url` | done |
| S10 | shell | Host / URL toggle in connection dialog — user request | done (verified in app; parser swap to D13 pending) |
| Q8 | query | Unit tests green (query 28/28) | done |
| Q9 | query | Confirm UPDATE/DELETE without WHERE; popup closes on focus loss | done (verified in app) |
| Q10 | query | Oracle/PG multi-word keyword highlighting | done (verified in app) |
| Q11 | query | Plan tab (tree, est vs actual, cost, time, Raw) wired to `Connection::explain` | done (verified in app) |

### R1 status (2)
- Run 4: macOS arm64 build + bundle succeeded (8 min, Rust 1.98.1). Publishing failed: HTTP 403 "Resource not accessible by integration" — the repository limits GITHUB_TOKEN to read-only. Needs the owner to allow read and write workflow permissions, then re-run the failed release job.

### R1 status (3)
- The owner published pre-release `0.1.0-alpha.1` targeting the branch head → tag at `d64125b` (newer code, user's choice). Workflow now attaches builds to an existing tag (tag creation by the token is refused). Run 8 builds `d64125b` and attaches to `0.1.0-alpha.1`.

## Milestone alpha.2

| # | Owner | Ticket | Status |
|---|---|---|---|
| D16 | db | Object details: indexes, constraints (PK/FK/unique/check), and the server's own DDL (`pg_get_*`, `SHOW CREATE TABLE`, `DBMS_METADATA.GET_DDL`) | in progress |
| D17 | db | Safe edits: `Connection::apply_edits(table, key, changes) -> Result<…>` generating parameter-free, engine-quoted UPDATE/INSERT/DELETE by primary key, run in one transaction, returning the exact SQL for display | queued |
| E15 | explorer | "Table details" tab: Columns · Indexes · Constraints · DDL (read-only editor), opened from the tree (context menu + ⌘I) | queued (after D16) |
| Q13 | query | Inline cell editing for single-table results with a primary key: pending changes highlighted, "Review changes" shows the generated SQL, Apply / Discard (after D17) | queued |
| S14 | shell | Restore workspace on restart: open tabs, their SQL, connection per tab, active tab, sidebar width, window size | in progress |

## Version 2 (approved plan)

Phase 1 — panes and context (expanded after the Claude desktop reference; nothing from phase 2)

| # | Area | Ticket | Status |
|---|---|---|---|
| V1 | db + connections | Session schema awareness: current database/schema per session; location row `connection / database / schema ⌄` switches it and shows the exact statement (`SET search_path`, `USE`, `ALTER SESSION SET CURRENT_SCHEMA`) | design approved |
| V2 | explorer + db | Inspector pane on the right: Columns · Indexes · Constraints · DDL for the selected table; ⌘I (absorbs D16, E15) | design approved |
| V3 | query | Output dock from the panel's "⋯": position icons (bottom, right), Fill, Open in new window | design approved |
| V4 | explorer | Sidebar sections like "Pinned ⌄": Favorites, Recent, then schemas; each folds, hover "+" (Saved queries waits for V5) | design approved |
| V1.1 | shell | Title bar: sidebar toggle and back/forward (tab history) beside the window controls, as in Claude | queued |
| V1.2 | shell | View menu and palette entries for every pane with shortcuts: ⌘B sidebar, ⌘I inspector, ⌘J output, ⇧⌘M maximize output, ⇧⌘\ dock right/bottom | queued |
| V1.3 | query | Query tab title menu (chevron, like Claude's chat title): Rename, Duplicate, Move to connection, Copy SQL, Close others | queued |
| V1.5 | shell | Background completion dot: a query finishing in a tab you are not looking at marks that tab (and its connection tab) with a blue dot until seen | queued |
| V1.6 | query | One status row over the output (Claude's collapsed steps): "Ran 3 statements · 1 warning ›", opening to Messages | queued |
| V1.7 | shell | Empty states as a command list with shortcuts (Claude's pane picker): new tab, no connection, hidden output | queued |
| V1.8 | explorer | Sidebar row hover "⋯" menu (Preview, Details, Copy name, Favorite) and a "Group and sort" menu: group by schema/type, sort by name/size | queued |
| V1.9 | query | Location row tools on the right, as Claude's breadcrumb icons: Format SQL, word wrap, find (⌘F) | queued |
| V1.10 | shell | Pane memory: sizes, dock side, inspector and sidebar visibility kept per window across restarts (layout only; tab restore stays V8) | queued |
| V1.11 | all | Interaction pass: hover/pressed/focus states on every pane control, tooltips with shortcuts, light/dark screenshots | queued |

Phase 2 — data work: V5 saved queries · V6 safe edits (D17, Q13) · V7 grid filter/sort/find, copy as CSV/JSON/INSERT

Phase 3 — connections (candidates in docs/PHASE3.md), continuity and speed: V8 workspace restore (S14) · V10 performance budget (cold start < 400 ms, 1M-row scroll, typing < 16 ms)

Phase 4 — polish and release: V11 visual + accessibility pass · V12 v0.2.0 release (create `main`, release-asset permission, README screenshots) · V13 signed macOS releases: sign every build with one fixed Developer ID certificate (hardened runtime) and notarize it, so the Keychain keeps trusting Jnana across updates (no "allow access" prompt after each update) and Gatekeeper opens it without the right-click workaround. Needs from the owner: an Apple Developer account, the Developer ID Application certificate (.p12 + password) and an App Store Connect API key, stored as GitHub Actions secrets; the release workflow then signs, notarizes and staples. Can be pulled earlier than phase 4 once the secrets exist.

Done in v2 so far: column types hidden by default (Preferences › Results, tooltip on hover).

## Table tabs and per-tab inspector (approved canvas "Jnana: inspector per query tab")

- Everything below the query tab bar belongs to the tab in front; the inspector sits under the query tab bar, its header in line with the path bar.
- Run / Explain / Cancel live in the path bar.
- Table tabs: tied to one table; read-only table query (`SELECT * FROM <table> LIMIT 100;`) on top, run on open and with Ctrl+0 (⌘0), user SQL below; no duplicate tab per table; front table tab selects its table in the sidebar and inspector.
- Regular tabs open empty; the inspector keeps the last table tab's table ("From tab …", Go to tab).
- Inspector columns: Copy name, Insert at cursor (also double-click), Copy all names.
- Adaptive tab titles: front tab full; others shortened in the middle down to ~96px; tooltip with the full name.
- Tab switching: ⌘[ ⌘] connection tabs, ⌘⇧[ ⌘⇧] query tabs (not ⌘`, macOS window switching); the editor loses ⌘[ ⌘] outdent/indent. ⌘0 is the table query; ⌘1–⌘9 run statement n; ⌘E lists the open file's statements (like ⌘Y).

## Phase 22: the table tab is for viewing data (docs/PHASE22.md, canvas boards TT and DS22)

Branch `phase22/table-tab`. Each owner confirmed the plan against the code on 16 Dec.

**shell-owner** (`crates/ui`, `crates/app`). Do S22-1..7 first, because query-owner builds on them.
- S22-1: AppIcon gains Sigma, the sort marks, ColumnMenu, Edit and OpenAsQuery.
- S22-2: `IconButton::in_bar` with `RevealLabel`: a hover/focus label, 120 ms intent, a reduced-motion variant, and primary, dot, shortcut tooltip, disabled reason, selected and count (DS22 part 1).
- S22-3: `CountBadge`, with accent fill, dark figures and 99+ (part 3).
- S22-4: `ColumnHeader` with `HeaderMarks`: a 2×2 grid of pin, sort, filter and menu, with rest/hover/active states and right-aligned name and type (part 2).
- S22-5: `ViewRow`, `ViewsHeader` and `ViewsFooter`: one line or expanded SQL with a gradient fade, current ✓, and Previous/Next (part 4).
- S22-6: `DockedPanel` with `docked_split`: a resize grip that has keys, Esc only from inside, and `PaneLayout.docked_height` (part 5).
- S22-7: `ValueRow` and `ValueFooter`, with Idle, Running, Value, Failed and Off states (part 6).
- S22-8: the path row's actions: time, Edit, Raw, Copy ▾, Export…, a divider, and Open as query. Open as query replaces Duplicate for table tabs, in the tab menu and the bar-end ⋯; query tabs keep Duplicate.
- S22-9: a `TableTab` key context, where ⌘↵ re-runs the table query and ⌘F reuses find in results from anywhere in the tab.
- S22-10: the Activity toggle and the docked Activity panel.

**query-owner** (`crates/query`, `crates/activity`)
- Q22-1: the table tab without the editor, splitter, output bar or Messages. Strips move above the query bar. `render_path_actions` and `open_as_query_sql` for S22-8.
- Q22-2: Couldn't load, Couldn't connect, lost connection, refused or held run, Cancelled and Couldn't cancel, each shown in place of the grid with Retry and Copy error. Run's not-yet-run dot. Server notices go to this tab's Activity.
- Q22-3: header marks, right-aligned mono cells ending in one "…", and types always shown. This applies to table tabs only.
- Q22-4: Group by, where the limit still applies and the paging line reads "N groups · double-click one to see its rows". Move left/right and dragging columns. The "n hidden" chip.
- Q22-5: recent views: `table-views.json`, the Views list, the ask when edits are unsaved, and ⌥⌘[ ⌥⌘] (Alt+[ ] off macOS).
- Q22-6: Aggregation (Count, Sum, Average) in the column menu (Popover + List with ValueRow). One query per button, shown in Activity as the user's, with cancel and error states and the "as of" footer.
- Q22-7: the paging line's Activity toggle, and hosting the DockedPanel.

**Not yet assigned:** the palette entry Open as query, and making a double-click in Table details do nothing in a table tab (explorer-owner paths).
