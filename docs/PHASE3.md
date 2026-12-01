# Phase 3 candidates: connections (proposal, to be picked)

Today's dialog has Engine, Name, Environment, Host and port or a URL, User, Password (kept in the keychain), Require TLS, Test connection, and Save and connect.
Every item below needs a mockup and the user's approval before it is built.
Suggested core: 1–6, 7–8, 11, 12 (one keychain prompt per update), 14–16, 19–21, 24.

## New connection: simple by default
1. **Paste anything.** One field accepts a URL, a JDBC string, a `psql`/`mysql` command line or a `.env` line (`DATABASE_URL=…`), and fills in the form. The engine is detected automatically.
2. **Short form first.** Engine tiles, then Host, Database, User and Password. Port and TLS get sensible defaults. "Advanced options ⌄" stays collapsed until opened.
3. **Local quick start.** "Find local databases" scans the default ports and Docker containers and offers what it finds, already filled in.
4. **Plain-language test results.** For example "Connected · PostgreSQL 16.4 · 12 ms". Errors say what to do next ("Password rejected for user jnana", "Nothing is listening on localhost:5433. Is the server running?").
5. **Suggested name and environment.** A suggested name such as `shop on localhost`, which you can edit. The environment is guessed from the host (prod or staging in the name), and you confirm it.
6. **Connect, then pick.** After connecting, choose the database or schema from a list.

## Advanced options (behind "Advanced")
7. **SSH tunnel.** Host, user, key file or agent, jump hosts, and a test for each hop.
8. **TLS.** CA, client certificate and key, a verify mode (off / CA / full), and a preview of the server certificate.
9. **Engine-specific settings.**
   - Postgres: `search_path`, application name, statement timeout.
   - MySQL: charset and time zone.
   - Oracle: service name or SID, TNS alias, `tnsnames.ora` import, wallet.
10. **Session setup SQL.** Statements to run on every connect (`SET ROLE`, `ALTER SESSION SET NLS_DATE_FORMAT`, …).
11. **Safety per connection.** Read-only mode, confirm commits (the Production behaviour, available for any connection), row limit, and statement timeout.
12. **Credentials source.** Keychain (read silently, without the login password each time), ask every time, an environment variable, or `.pgpass` / `.my.cnf`. Cloud IAM tokens (RDS, Cloud SQL) later. No fingerprint unlock (user decision).
    - **At most one keychain prompt per update (requirement).** macOS asks once per keychain item when the app binary changes, so N saved connections would mean N prompts. Store all saved passwords in one keychain item (a single encrypted entry, migrated from the per-connection items) and keep it in memory for the session, so an update costs one prompt ("Always Allow") and no more. Signed releases (V13) remove even that one.
13. **Appearance.** A tab colour and label, beyond the amber Production marker.

## Edit connection
14. **Same form as New connection.** It opens on the section you came from (for example, "Edit SSH…" from a tunnel error).
15. **Duplicate connection.**
16. **Reconnect to apply.** Editing a connection that's open shows "Reconnect to apply", and unsaved work is never dropped silently.
17. **Export and import.** Export and import connections without passwords. Import from DBeaver, DataGrip, TablePlus and `pg_service.conf`.
18. **Organise.** Folders and tags in the connection list, search, and pinned favourites.

## Connection state and upkeep
19. **Clear status everywhere.** In the tab, the sidebar and the status bar: connecting, connected, reconnecting, lost, idle-disconnected. Latency shows on hover.
20. **Keep-alive.** A configurable ping. A dropped connection reconnects on next use, with one clear notice. Nothing is ever retried automatically.
21. **Open-transaction guard.** A marker for each session, a warning before closing or reconnecting, and auto-rollback after N minutes.
22. **Session view.** Server pid, database and schema, the open transaction, and the running statement, with Cancel and Kill session where privileges allow.
23. **Sessions.** One session per query tab, or one shared session, with the session count visible.
24. **Restore on launch.** Only connections that were open come back, and lazily. Production is never auto-connected without a click.
25. **Connection log.** Timestamps, the last error, and "Copy diagnostics" (with secrets removed).
26. **Password expiry.** Detect an expired password and offer to change or update it in place.

---

# Phase 3 build (approved)

The canvas "Jnana v2 phase 3: connections" is approved: https://claude.ai/artifact/WS4H6L8UoUAvZGWvFrQzia
- A local copy is in `/tmp/claude-0/-home-user-Jnana/fa6c49f0-19aa-5f0b-a7d3-2122f911c66e/scratchpad/p3/project/`.
- `ConnDialog.dc.html` holds every dialog state; `Shell.dc.html` holds the window states. Each board names its state.
- The user may have moved boards on the canvas since then, but the content matches.
- Fingerprint unlock is dropped. Build the per-board scope below and nothing beyond it.

## Working rules
Same as `docs/PHASE2.md`:
- Edit only your paths.
- Never run cargo or touch `.build/` except `touch .build/ready/<owner>`.
- Commit your paths with the two attribution lines.
- Don't push or branch.
- Add tests (unit, headless UI, and live where it applies).
- Screenshots only with the existing binary through `script/ui-shot.sh`, on your own display: core :92, dialog :91, shell :90.

## Owners
| Owner | Paths | Scope |
|---|---|---|
| core | `crates/db/**`, `dev/**` | Profile model, parsing, discovery, staged connect with classified errors, SSH tunnel, TLS, engine settings, session SQL, safety, keep-alive, transactions, keychain |
| dialog | `crates/connections/**` | The whole New / Edit / Duplicate connection dialog flow and the first-run start screen content |
| shell | `crates/app/**`, `crates/ui/**`, `crates/explorer/**`, `crates/query/**`, `crates/scripts/**` | Status states everywhere, reconnect notice, transaction guard and Production commit strip, restore on launch, first-run window, wiring |

## Contracts

### core (`jnana-db`)
- **Profile.** `ConnectionProfile` gains these fields, all `#[serde(default)]` so old `connections.json` files still load:
  - `ssh: Option<SshTunnel{host, port, user, auth: SshAuth{KeyFile(path)|Agent|Password}, jumps: Vec<SshHop>}>`
  - `tls_mode: TlsMode{Off|Prefer|Require|VerifyCa|VerifyFull}`, plus `ca_cert`, `client_cert` and `client_key` paths. The old `tls: bool` maps to `Require`.
  - `read_only: bool`, `confirm_commits: bool` (Production always confirms), `row_limit: Option<usize>`, `statement_timeout: Option<Duration>`
  - `password_source: PasswordSource{Keychain|AskEachTime}`
  - `engine_settings`:
    - Postgres: search_path, application_name
    - MySQL: charset, collation, time_zone, sql_mode
    - Oracle: `connect_by: Service|Sid|Tns(alias)`, `connect_as: Normal|Sysdba`, NLS settings, wallet path
  - `session_sql: String`
  - `color: Option<TabColor>`
- **`jnana_db::parse::connection_string(text) -> Result<ParsedConnection>`.** Accepts a URL (postgres, mysql, mariadb, oracle), JDBC, a `psql` or `mysql` command line, a `.env` line (`DATABASE_URL=…`) and EZConnect. It returns the engine, the fields, the TLS mode and `notes` (for example "TLS required"). Never log the password.
- **`jnana_db::discover::local() -> Vec<Found>`.** Probes localhost on the default ports and checks `docker ps` (only if the docker CLI exists, with a short timeout). Each found database comes with its engine, version where it can be read, host, port and a database or service hint.
- **`jnana_db::tns::aliases(path?) -> Vec<TnsAlias>`.** Reads `$TNS_ADMIN` or `~/oracle/network/admin/tnsnames.ora`.
- **`Connection::connect_staged(profile, progress: impl Fn(Stage, StageState)) -> Result<Connection, ConnectError>`.**
  - Stages are `Reach(host:port) → Tunnel(per hop) → Tls → SignIn(user) → Open(db | "Select db" | service)`. Each stage reports its timing.
  - `ConnectError { stage, kind: Unreachable|PortClosed{suggest_port}|TlsRequired|TlsVerify|AuthFailed|UnknownDatabase|TunnelFailed{hop}|Timeout|Other, message (verbatim), fix: Option<Fix> }`, where `Fix` is `UsePort(u16)`, `EnableTls` or `EditSsh`.
  - `Connection::list_databases()` and `list_schemas(db)` back the "pick database" step.
- **SSH tunnel.** Built in pure Rust; prefer `russh`, and keep the dependency small. It forwards a local port. Agent auth uses `SSH_AUTH_SOCK`. Jump hosts are chained. `test_tunnel(ssh) -> Vec<HopResult{ok, ms, error}>`.
- **Safety.**
  - Read-only is enforced on the session where the engine supports it (PG `default_transaction_read_only`, MySQL `SET SESSION TRANSACTION READ ONLY`). Before each run there is also a statement check: writes are refused with the message "nfs-prod is read-only".
  - The statement timeout is applied per engine.
- **Session.**
  - `session_sql` runs after every connect and reconnect.
  - Keep-alive is a configurable ping.
  - `SessionLost` is detected on next use, and the session reconnects once on next use with one notice. A statement that failed is never retried on its own.
- **Transactions.**
  - `Connection::in_transaction()`.
  - The Production / `confirm_commits` mode: a run containing writes runs inside BEGIN and returns `PendingCommit{statements, rows_changed}`. Then `commit()` / `rollback()`.
  - Auto-rollback after N minutes (default 5) uses a timer the UI can read.
  - On MySQL and Oracle, DDL is flagged before the run as `ImplicitCommit` so the UI can confirm it first.
- **Keychain.**
  - All saved passwords live in **one** keychain item, a serde map keyed by connection id. On first start, Jnana migrates the old per-connection items into it and then deletes them.
  - It's read once and cached in memory for the session, so an update costs at most one macOS prompt.
  - "Ask each time" stores nothing.
- **Recent hosts:** a list of `(host, connection names)` for the host dropdown.

### dialog (`jnana-connections`)
Build exactly the boards' dialog states:
- Main (start), ManualEngine, Manual (with the recent-hosts dropdown), PasteFilled, LocalScanning, LocalFind, LocalNone, LocalFilled
- FormMySQL, FormOracle, FormOracleTNS
- Connecting (checklist), TestErrors (inline field errors, "fix and retry", Copy details), Unreachable ("Save without connecting")
- SaveAs (name, environment guessed from the host, Production line and switches, tab colour), PickDatabase
- AdvancedSSH, AdvancedTLS, AdvancedSafety, with collapsed summaries for engine settings, session SQL and password source
- EditConnection (banner, Changes list, ⋯ menu, "Save and reconnect"), Duplicate

Also required:
- the live preview of the connection string, with the password masked and Copy;
- pasting anywhere in the empty dialog;
- Enter and Esc;
- focus rings;
- a 560px width.

Entry points: `open_connection_dialog(Mode::New | Edit(id, section) | Duplicate(id))`. The first-run content is the same start view, rendered by `StartView`, which the shell embeds in the window.

### shell
- **StatusStates.** Each state differs by shape as well as colour: connected is a filled dot, idle a hollow dot, connecting or reconnecting a spinner ring, lost a ✕. Show them in the connection tab, the sidebar header and the status bar, with words and a hover tooltip ("Connected · 12 ms").
- **KeepAlive notice.** "Reconnected to nfs-prod. Your last statement did not run; run it again." with Run again and Dismiss.
- **Production commit strip** (boards ProdConfirm, ProdConfirmFile, ProdDDL on the phase 2 canvas, and TxGuard here):
  - the Uncommitted pill;
  - the strip with Roll back / Commit and the auto-rollback timer;
  - pending marks in the gutter;
  - the ImplicitCommit pre-run dialog;
  - TxGuard on closing a tab or reconnecting (Cancel has the default focus).
- **Restore.** Connections that were open come back lazily. Production waits for a click. Add "Connect all except Production", with a list of the restored connections and their states.
- **FirstRun.** With no saved connections, the window shows `StartView` in place of the workspace.
- **Wiring.** "Edit SSH…" and "Edit connection" open the dialog on the right section. Saving an open connection shows "Reconnect to apply".
- **Read-only.** Read-only connections show a quiet "Read-only" label in the path bar, and the Edit toggle is disabled with the reason.
