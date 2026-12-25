# jnana-db

Engine layer for Jnana: PostgreSQL, MySQL/MariaDB and Oracle sessions, schema
introspection, the activity log, settings storage and UI formatting helpers.
No UI code; everything is `Send + Sync` and runs on a shared tokio runtime.

## Runtime

The drivers need a tokio reactor, which GPUI's executor does not provide.
`jnana_db::runtime()` is a process-wide 2-thread runtime and `jnana_db::spawn(fut)`
runs a future on it; the returned `JoinHandle` can be awaited from any executor.

## Connections

`Connection::open(profile, log) -> Arc<Connection>` opens, per engine:

| | Session (user statements) | Metadata (schema browsing, cancel) |
|---|---|---|
| PostgreSQL | one `PgConnection` behind a tokio mutex | lazy `PgPool`, max 2 |
| MySQL | one `MySqlConnection` behind a tokio mutex | lazy `MySqlPool`, max 2 |
| Oracle | one `oracle_rs::Connection` (statement cache off) | a second `oracle_rs::Connection` |

Schema browsing (`list_objects`, `list_columns`, `load_schema` →
`SchemaSnapshot`) runs on the metadata side, so the sidebar keeps working while
a long query runs.

**Text protocol.** PostgreSQL and MySQL statements go through `sqlx::raw_sql`
(simple/text protocol): no prepare round trip, every value arrives as text and
is shown as the server formats it (PG booleans are mapped `t`/`f` → `true`/`false`;
undecodable MySQL bytes as hex). A zero-row SELECT yields no row to read columns
from, so the columns come from `Executor::prepare` + `Statement::columns()`.

**Statement splitting.** `sql::split_statements` / `split_with_ranges` use the
shared lexer in `sql.rs`, which knows PostgreSQL dollar quotes, MySQL backticks
and `#` comments, Oracle `q'[...]'` literals and `/`-terminated PL/SQL blocks.
Comments before a statement and the trailing `;` are dropped. `run_script` stops
at the first error; `run_statement_at(src, cursor, limit)` runs the statement
under the cursor and returns its byte range for highlighting.

**Row limit.** Fetching stops at `row_limit`; `truncated` is set only if the server
had another row. PostgreSQL then cancels the rest (`pg_cancel_backend`, skipped
inside a transaction because it would abort it) and MySQL runs `KILL QUERY`; both
drain the session with a ping, so the next statement starts clean. Oracle simply
stops fetching.

## Cancel

| Engine | Mechanism | Notes |
|---|---|---|
| PostgreSQL | `SELECT pg_cancel_backend(pid)` on the metadata pool | fails with SQLSTATE 57014 |
| MySQL | `KILL QUERY <connection id>` on the metadata pool | fails with ERROR 1317 |
| Oracle | `ALTER SYSTEM CANCEL SQL 'sid,serial'` on the metadata session | needs ALTER SYSTEM; the serial comes from `DBMS_DEBUG_JDWP` (PUBLIC by default) |

Oracle limitation: without ALTER SYSTEM the cancel fails with the server's
error and the statement runs to completion. If `DBMS_DEBUG_JDWP` was revoked
from PUBLIC, the serial is unknown and `cancel()` says so. A
TNS break marker needs no privilege and was tried (see `BreakHandle` below):
Oracle Free 23ai ignored it during `DBMS_SESSION.SLEEP`, and with an urgent
out-of-band byte the session hung on its next call, so it is not used. Cancel
when nothing runs is a no-op on Oracle.

## Streaming

`run_streaming(script, limit, tx: mpsc::Sender<StreamEvent>)` sends, per
statement, `Started`, `Columns` (also for zero rows), `Rows` chunks and `Done`
with a `StreamSummary` (outcome, elapsed, time to first rows). The first
`FIRST_CHUNK_ROWS` (100) rows go out as soon as they are fetched, then
`CHUNK_ROWS` (2,000), or whatever arrived within 100 ms. The bounded channel gives
back-pressure; dropping the receiver stops the fetch like hitting the limit.
`run_script` uses the same path, collecting into a `ResultSet` instead.

## Session state

- **The session** (`session.rs`) is the one owner of link, transaction and run
  state. `SessionCore::apply(input, now, policy)` is a pure state machine and the
  only code that changes it; `Session` holds it behind one lock, fans events out
  and runs the upkeep task (tick, keep-alive, the one automatic ROLLBACK).
  `Connection::snapshot()` reads it; `Connection::events()` streams
  `SessionEvent`s (first `State`, then every change: `TxnOpened`,
  `TxnCommitted`, `TxnRolledBack { cause }`, `DdlExecuted`, `LogAppended`,
  `Reconnected`, `ReconnectFailed`). `is_alive`, `in_transaction`, `status`,
  `latency` and `auto_rollback_in` are thin reads of the snapshot.
- **Transactions.** The core follows `sql::txn_effect` on successful
  statements. PostgreSQL/MySQL are autocommit: `BEGIN` / `START TRANSACTION` open;
  `COMMIT`, `ROLLBACK`, `END`, `ABORT` close, and MySQL DDL commits implicitly.
  Oracle: DML (`INSERT`/`UPDATE`/`DELETE`/`MERGE`/`LOCK`) opens; `COMMIT`,
  `ROLLBACK` and DDL close. `ROLLBACK TO` never closes. `commit(txn)` /
  `rollback(txn)` run the statement as a user entry in the activity log, or
  return `TxnError::Gone` (sending nothing) when `txn` is not the open one.
- **Liveness.** After every failed statement the session is pinged; `is_alive()`
  turns false when the ping fails (e.g. the backend was terminated).
  `check_alive()` pings on demand.
- **Activity log.** Every statement sent is recorded as `Origin::User` or
  `Origin::Internal` (connect, schema queries, cancel, disconnect) with timing and
  status; the log is capped at 5,000 entries.

## Settings storage

`Store` keeps `connections.json` (profiles, including passwords) and
`preferences.json` in `$JNANA_CONFIG_DIR`, else `<OS config dir>/jnana`. Writes
are atomic (temp file, fsync, rename); on Unix files are created 0600 and the
directory 0700. A missing file loads as empty or defaults; a corrupt file is an
error and is never overwritten. `Preferences` uses serde defaults, so older files
keep loading as fields are added.

**A cut exchange (Oracle).** An Oracle response doesn't say which request it
answers. A session whose call was dropped or broke off part-way through its
answer is closed by the driver (patch 30) and reported lost before anything
else is sent on it; sqlx instead reads a cut PostgreSQL or MySQL exchange to
its end. Test without a server: `cargo test -p oracle-rs --lib connection::tests`; with
one: `live_oracle_cut_exchange`.

## Vendored oracle-rs

`vendor/oracle-rs` is oracle-rs 0.1.7 with fixes marked `jnana patch`; details
in [`vendor/oracle-rs/JNANA-PATCHES.md`](vendor/oracle-rs/JNANA-PATCHES.md):

1. MARKER packets used a 2-byte length under large SDU, so every server error
   dropped the connection.
2. Error info skipped the two 20c fields, so messages were read from the wrong
   offset.
3. Responses spanning several TNS packets were parsed from the first packet only;
   the parsers now report underflow and the caller appends packets.
4. "More rows" was always false after the prefetch and was misparsed on fetch.
5. Fetch requests had the wrong length, sequence number and no token number
   (23ai), so every `fetch_more` dropped the connection.
6. `BreakHandle` (experimental, unused): in-band INTERRUPT marker on a duplicated
   socket.
7. Oracle 19c (patches 9 to 11): the client no longer offers out-of-band
   breaks (the handshake hung), the 20c error fields are skipped only on 20c+
   servers (every call hit a buffer underflow and then waited forever), and a
   listener refusal keeps its ORA code (unknown service or SID).
8. The connect timeout is applied (patch 12): a server that accepts the socket
   and then goes quiet ends in a timeout error (30 s per session in Jnana)
   instead of an endless wait.
9. Cursors are closed (patch 13): every statement used to leave a server cursor
   open, so a session failed with ORA-01000 after about 300 statements.
10. Queries selecting a LONG or LONG RAW column returned no rows (patch 14).
11. Proxy authentication (patch 15): a user written as `proxy[target]` logs in
    with the proxy account's password and gets a session as `target`.
12. Values repeated from the row before were lost from the second fetch batch on
    (patch 16): they came back NULL, e.g. a blank schema for most objects.

## Performance

Fetching 100,000 rows × 6 columns from the local servers (debug build, run by
the `live_fetch_timing` test; `cargo run --release -p jnana-db --example
fetch_timing` measures a release build):

| Engine | Collect | Rows/s | Streaming: first rows | Streaming: total |
|---|---|---|---|---|
| PostgreSQL 16 | 477 ms | 209k | 1.59 ms | 509 ms |
| MariaDB 10.11 | 452 ms | 221k | 1.46 ms | 464 ms |
| Oracle Free 23ai | 1.20 s | 83k | 4.65 ms | 1.23 s |

## Tests

- `cargo test -p jnana-db`: lexer, transaction rules, formatting, store, chunking.
- `RUST_MIN_STACK=8388608 JNANA_LIVE_TESTS=1 cargo test -p jnana-db --test live -- --test-threads=1`
  (a debug live test overflows the 2 MB default stack):
  runs against the servers in CLAUDE.md. It covers connect, typed rows, zero-row
  columns, errors with server codes, DML counts, truncation, cancel, streaming,
  transactions, schema browsing, the activity log, dropped sessions and the
  timings. Every step has a 30 s timeout.

## Phase 3: connections

| API | What it does |
|---|---|
| `ConnectionProfile` | New fields (all `serde(default)`): `ssh`, `tls_mode` + `ca_cert` / `client_cert` / `client_key`, `read_only`, `confirm_commits`, `row_limit`, `statement_timeout`, `auto_rollback` (default 5 min), `keep_alive` (default 60 s), `password_source`, `engine_settings`, `session_sql`, `color`. The old `tls: bool` loads as `TlsMode::Require`. Helpers: `suggested_name()`, `masked_url()`, `ezconnect()`, `confirms_commits()`, `Environment::guess(host)`. `Debug` never prints secrets. |
| `parse::connection_string(text)` | URL, JDBC, `psql` / `mysql` command line, conninfo, `.env` line, EZConnect, TNS descriptor → `ParsedConnection { engine, source, fields, tls_mode, oracle_connect_by, notes }`; `apply_to(&mut profile)`, `to_profile()`. |
| `discover::local()` | Probes 127.0.0.1 on 5432/5433/3306/3307/1521/1522 (MySQL version from its greeting) and `docker ps` (3 s limit) → `Vec<Found>`; `Found::location()`, `to_profile()`. |
| `tns::aliases(path?)`, `tns::find(alias, path?)` | `tnsnames.ora` from `$TNS_ADMIN`, `~/oracle/network/admin`, `$ORACLE_HOME/network/admin`; follows `IFILE`. |
| `Connection::connect_staged(profile, log, progress)` | `Reach → Tunnel(per hop, then the forward) → Tls → SignIn → Open`, each reported as `Running` then `Done{elapsed, detail}` / `Failed` / `Off` (TLS off) / `Skipped`; `Stage::tunnel_steps` lists the SSH steps before they run. Errors: `ConnectError { stage, kind, title, hint, message, fix }` (no password or SSH secret in it) with `details(&profile)` for Copy details. `Connection::open` is the same without progress. |
| `list_databases()`, `list_schemas(db)` | The pick-database step, with sizes and table / view counts. |
| `tls::server_certificate(profile)`, `Connection::server_certificate()` | `CertInfo { subject, issuer, names, not_after, sha256, matches_host, verified }`. |
| `ssh::test_tunnel(ssh)`, `test_tunnel_to(ssh, host, port)` | One `HopResult { label, ok, ms, error }` per hop (and the forward). Tunnels use `russh` (ring); agent via `SSH_AUTH_SOCK`; host keys checked against `~/.ssh/known_hosts` (a changed key is refused, an unknown host accepted). |
| Safety | Read-only: the session is opened read-only (PG, MySQL) and writes are refused before they are sent ("<name> is read-only."). Statement timeout: PG `statement_timeout`, MySQL `max_execution_time`, MariaDB `max_statement_time`, Oracle a client-side cancel. `safety::classify`, `implicit_commits`. |
| Session | `session_sql` and engine settings run after every connect and reconnect. Upkeep task (in the `Session`): keep-alive ping when idle (link → `Lost` on failure, never retried), and auto-rollback. The next use of a lost session reconnects once and returns "Reconnected to X. Your last statement did not run; run it again." with `SessionEvent::Reconnected`. `events()` streams every change; `snapshot()` reads the state. |
| Transactions | Confirm-commits (and Production) runs with writes start with `BEGIN`; `snapshot().txn` → `TxnInfo { id, opened_by, opened_at, last_activity, deadline, writes, rows_changed }`; `commit(txn)` / `rollback(txn)`; `auto_rollback_in()`; `implicit_commits(script)` for the ImplicitCommit dialog (MySQL / Oracle DDL). |
| Keychain | One item (`dev.jnana.connections` / `saved-passwords`) holding every password and SSH secret, read once per process; the old per-connection items are migrated and deleted on first start. "Ask each time" stores nothing. |
| Recent hosts | `Store::load_recent_hosts()`, `note_recent_host(&profile)`, `RecentHosts::list(&profiles)` → `(host, "shop, analytics")`. |
