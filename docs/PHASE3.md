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
