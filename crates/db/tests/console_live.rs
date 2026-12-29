//! Live tests of the terminal console (phase 6) on the local databases
//! (`dev/start-dbs.sh`). Run with `JNANA_LIVE_TESTS=1`.

use std::sync::Arc;
use std::time::Duration;

/// Timing of big results on the lab data (dev/seed_lab_*.sql).
mod fetch_timing;

use jnana_db::console::{self, Console, ConsoleDefaults, EndTxn, FileOp, Meta, OnError, PromptState, Step, TerminalSession};
use jnana_db::{ActivityLog, Borrower, Connection, ConnectionProfile, Engine, Gated, Outcome, RunRequest, StatementResult};

fn enabled() -> bool {
    let on = std::env::var("JNANA_LIVE_TESTS").is_ok_and(|v| v == "1");
    if !on {
        eprintln!("skipped: set JNANA_LIVE_TESTS=1 to run live database tests");
    }
    on
}

fn oracle_up() -> bool {
    let up = std::net::TcpStream::connect_timeout(&"127.0.0.1:1521".parse().unwrap(), Duration::from_secs(1)).is_ok();
    if !up {
        eprintln!("skipped: Oracle is not running on localhost:1521 (docker start oracle)");
    }
    up
}

fn profile(engine: Engine) -> ConnectionProfile {
    let mut p = ConnectionProfile::new(engine);
    p.name = format!("live console {}", engine.label());
    match engine {
        Engine::Postgres => {
            p.user = "postgres".into();
            p.database = "shop".into();
        }
        Engine::MySql => {
            p.host = "127.0.0.1".into();
            p.user = "jnana".into();
            p.database = "shop".into();
        }
        Engine::Oracle => {
            p.user = "jnana".into();
            p.database = "FREEPDB1".into();
        }
    }
    p.password = "jnana".into();
    p
}

const STEP: Duration = Duration::from_secs(30);

async fn step<T>(what: &str, f: impl std::future::Future<Output = T>) -> T {
    tokio::time::timeout(STEP, f).await.unwrap_or_else(|_| panic!("{what}: no answer within {STEP:?}"))
}

/// One statement through the gate, confirming once when asked.
async fn sql(t: &TerminalSession, text: &str) -> StatementResult {
    sql_as(t, text, None).await
}

/// [`sql`] for a statement the console wrote for `typed` (as the terminal
/// runs it, with [`Console::typed_for`]).
async fn sql_as(t: &TerminalSession, text: &str, typed: Option<&str>) -> StatementResult {
    let (h, d) = t.start_console_typed(text, typed, 10_000, RunRequest::default());
    let g = step(text, d).await.expect("run");
    drop(h);
    match g {
        Gated::Ran(r) => r,
        Gated::NeedsConfirmation(c) => {
            let (h, d) = t.start_console_typed(text, typed, 10_000, RunRequest::with_token(Some(c.token)));
            let g = step(text, d).await.expect("run");
            drop(h);
            g.ran().expect("confirmed")
        }
        Gated::Refused(r) => panic!("{text}: refused {r:?}"),
    }
}

/// What a terminal shows for `input`: each step run as the terminal tab
/// runs it. `data`: the text of a file a data load reads.
async fn exec(t: &TerminalSession, c: &mut Console, input: &str, data: Option<&str>) -> String {
    let mut out = Vec::new();
    for s in c.parse(input) {
        match s {
            Step::Sql { text, expanded, .. } => {
                let typed = c.typed_for(&text).map(str::to_string);
                let r = sql_as(t, &text, typed.as_deref()).await;
                c.observe(&r, t.snapshot().txn.is_some());
                // As the terminal: DBMS_OUTPUT above the result, the other
                // follow-ups (more result sets, warnings) below it.
                let mut below = Vec::new();
                for m in c.follow_up(&r.sql) {
                    if m == Meta::ServerOutput {
                        let lines = step("dbms_output", console::server_output(t)).await.expect("dbms_output");
                        if let Some(o) = c.server_output(lines) {
                            out.push(o);
                        }
                    } else {
                        let o = step("follow-up", console::describe(t, &m, &c.formatter())).await.expect("follow-up");
                        if !o.is_empty() {
                            below.push(o);
                        }
                    }
                }
                out.push(c.format(&r, expanded));
                out.extend(below);
            }
            Step::Meta(m) => out.push(step("describe", console::describe(t, &m, &c.formatter())).await.expect("describe")),
            Step::File(FileOp::ReadData { table, columns, format, .. }) => {
                let n = step("copy in", console::copy_in(t, &table, &columns, &format, data.expect("data"), RunRequest::default()))
                    .await
                    .expect("copy in")
                    .ran()
                    .expect("ran");
                out.push(c.copied(n, Duration::ZERO));
            }
            Step::File(FileOp::WriteData { query, format, .. }) => {
                let (_, text) = step("copy out", console::copy_out(t, &query, &format, RunRequest::default(), || Ok(Vec::new())))
                    .await
                    .expect("copy out")
                    .ran()
                    .expect("ran");
                out.push(String::from_utf8(text).expect("UTF-8"));
            }
            Step::Output(o) | Step::Error(o) => out.push(o),
            other => out.push(format!("{other:?}")),
        }
    }
    out.join("\n")
}

async fn open(engine: Engine) -> (Arc<Connection>, TerminalSession, Console) {
    open_as(profile(engine)).await
}

async fn open_as(p: ConnectionProfile) -> (Arc<Connection>, TerminalSession, Console) {
    let engine = p.engine;
    let conn = step("connect", Connection::open(p, ActivityLog::default())).await.expect("connect");
    // The client's own defaults: the transcripts below are the clients'.
    let t = step("open terminal", conn.open_terminal(Borrower(9001), &ConsoleDefaults::native(engine))).await.expect("open terminal");
    assert!(t.id.is_terminal());
    let pool = conn.pool();
    assert_eq!(pool.terminals.len(), 1);
    assert_eq!(pool.terminals[0].holder, Borrower(9001));
    assert!(pool.conn(t.id).is_none(), "a terminal is not a query connection");
    let mut c = Console::new(engine);
    c.set_server_version(&t.server_info().version);
    (conn, t, c)
}

/// The terminal's connection closes when the tab drops it.
async fn closes_on_drop(conn: &Connection, t: TerminalSession) {
    drop(t);
    for _ in 0..100 {
        if conn.pool().terminals.is_empty() {
            return;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    panic!("the terminal connection stayed open");
}

fn has(out: &str, part: &str) {
    assert!(out.contains(part), "expected {part:?} in:\n{out}");
}

/// The rows of `table` as another connection sees them: what a terminal
/// wrote is there only once it is committed.
async fn seen_by_another(engine: Engine, table: &str) -> String {
    let (conn, t, _c) = open(engine).await;
    let r = sql(&t, &format!("SELECT COUNT(*) FROM {table}")).await;
    let n = match &r.outcome {
        Outcome::Rows(rs) => rs.cell(0, 0).unwrap_or_default().to_string(),
        other => panic!("count of {table}: {other:?}"),
    };
    closes_on_drop(&conn, t).await;
    conn.close().await;
    n
}

async fn postgres() {
    let (conn, t, mut c) = open(Engine::Postgres).await;
    // The server details follow the current schema.
    assert_eq!(t.server_info().current_schema, "public");
    exec(&t, &mut c, "SET search_path TO pg_catalog, public;", None).await;
    assert_eq!(t.server_info().current_schema, "pg_catalog");
    exec(&t, &mut c, "SET search_path TO public;", None).await;
    assert_eq!(t.server_info().current_schema, "public");
    exec(&t, &mut c, "DROP TABLE IF EXISTS jnana_console_t;", None).await;
    let out = exec(&t, &mut c, "CREATE TABLE jnana_console_t (id int PRIMARY KEY, name text NOT NULL, amount numeric(10,2));", None).await;
    has(&out, "CREATE TABLE");
    // Every write waits for COMMIT, the table's creation too.
    exec(&t, &mut c, "COMMIT;", None).await;
    let out = exec(&t, &mut c, "\\copy jnana_console_t from 'in.csv' csv", Some("1,a,1.50\n2,\"b, c\",\n")).await;
    assert_eq!(out, "COPY 2");
    assert!(t.snapshot().txn.is_some(), "the copied rows wait for COMMIT");
    assert_eq!(seen_by_another(Engine::Postgres, "jnana_console_t").await, "0", "hidden before COMMIT");
    exec(&t, &mut c, "COMMIT;", None).await;
    assert!(t.snapshot().txn.is_none());
    assert_eq!(seen_by_another(Engine::Postgres, "jnana_console_t").await, "2", "visible after COMMIT");
    exec(&t, &mut c, "DELETE FROM jnana_console_t;", None).await;
    exec(&t, &mut c, "ROLLBACK;", None).await;
    assert_eq!(seen_by_another(Engine::Postgres, "jnana_console_t").await, "2", "gone after ROLLBACK");
    let out = exec(&t, &mut c, "SELECT * FROM jnana_console_t ORDER BY id;", None).await;
    has(&out, " id | name | amount");
    has(&out, "  1 | a    |   1.50");
    has(&out, "(2 rows)");
    let out = exec(&t, &mut c, "SELECT id, name FROM jnana_console_t WHERE id = 2 \\gx", None).await;
    has(&out, "-[ RECORD 1 ]");
    has(&out, "name | b, c");
    let out = exec(&t, &mut c, "\\d jnana_console_t", None).await;
    has(&out, "Table \"public.jnana_console_t\"");
    has(&out, "PRIMARY KEY, btree (id)");
    has(&out, " name   | text          |           | not null |");
    // Describe output ignores \pset null: psql prints empty cells there.
    exec(&t, &mut c, "\\pset null '(null)'", None).await;
    let out = exec(&t, &mut c, "\\d jnana_console_t", None).await;
    assert!(!out.contains("(null)"), "{out}");
    let out = exec(&t, &mut c, "SELECT amount FROM jnana_console_t WHERE id = 2;", None).await;
    has(&out, "(null)");
    exec(&t, &mut c, "\\pset null ''", None).await;
    // A `:var` in the statement: the result says what ran.
    exec(&t, &mut c, "\\set cid 2", None).await;
    let out = exec(&t, &mut c, "SELECT name FROM jnana_console_t WHERE id = :cid;", None).await;
    has(&out, "Ran as: SELECT name FROM jnana_console_t WHERE id = 2");
    let out = exec(&t, &mut c, "\\dt jnana_console*", None).await;
    has(&out, "List of relations");
    has(&out, "jnana_console_t | table");
    let out = exec(&t, &mut c, "\\copy (SELECT id FROM jnana_console_t ORDER BY id) to 'out.csv' csv header", None).await;
    assert_eq!(out, "id\n1\n2\n");
    let out = exec(&t, &mut c, "SELECT * FROM jnana_nope;", None).await;
    has(&out, "ERROR:  relation \"jnana_nope\" does not exist\nLINE 1: SELECT * FROM jnana_nope;\n                      ^");
    // F10: notices, in order with their severity, before the command tag.
    let out = exec(&t, &mut c, "do $$ begin raise notice 'hello from a notice'; raise warning 'and a warning'; end $$;", None).await;
    assert_eq!(out, "NOTICE:  hello from a notice\nWARNING:  and a warning\nDO", "{out}");
    // A DO may write, so it waits too: end it before the one that fails.
    exec(&t, &mut c, "COMMIT;", None).await;
    // Detail and hint as psql prints them; a statement that then fails
    // still shows what it raised, before its error.
    let out = exec(
        &t,
        &mut c,
        "do $$ begin raise notice 'before' using detail = 'the detail', hint = 'the hint'; perform 1/0; end $$;",
        None,
    )
    .await;
    has(&out, "NOTICE:  before\nDETAIL:  the detail\nHINT:  the hint\nERROR:  ");
    // Nothing is left over for the next statement.
    let out = exec(&t, &mut c, "SELECT 1 AS one;", None).await;
    assert!(!out.contains("NOTICE"), "an old notice repeated:\n{out}");
    // A failed statement in a transaction: =!> until ROLLBACK.
    exec(&t, &mut c, "BEGIN;", None).await;
    exec(&t, &mut c, "SELECT 1/0;", None).await;
    let state = PromptState { database: Some("shop".into()), user: "postgres".into(), in_txn: t.snapshot().txn.is_some(), superuser: false };
    assert_eq!(c.prompt(&state), "shop=!>");
    let out = exec(&t, &mut c, "SELECT 1;", None).await;
    has(&out, "current transaction is aborted");
    exec(&t, &mut c, "ROLLBACK;", None).await;
    assert!(!c.txn_failed());
    exec(&t, &mut c, "DROP TABLE jnana_console_t;", None).await;
    exec(&t, &mut c, "COMMIT;", None).await;
    closes_on_drop(&conn, t).await;
    conn.close().await;
}

async fn mysql() {
    let (conn, t, mut c) = open(Engine::MySql).await;
    assert_eq!(exec(&t, &mut c, "use shop;", None).await, "Database changed");
    // `use` updates the server details' database; MariaDB has no schema apart.
    assert_eq!(t.server_info().current_database, "shop");
    assert_eq!(t.server_info().current_schema, "");
    exec(&t, &mut c, "DROP TABLE IF EXISTS jnana_console_t;", None).await;
    exec(&t, &mut c, "CREATE TABLE jnana_console_t (id int PRIMARY KEY, name varchar(20), amount decimal(10,2));", None).await;
    let out = exec(
        &t,
        &mut c,
        "LOAD DATA LOCAL INFILE 'in.csv' INTO TABLE jnana_console_t FIELDS TERMINATED BY ',' ENCLOSED BY '\"' IGNORE 1 LINES (id, name, amount);",
        Some("id,name,amount\n1,a,1.50\n2,\"b, c\",\\N\n"),
    )
    .await;
    has(&out, "Query OK, 2 rows affected");
    assert!(t.snapshot().txn.is_some(), "the loaded rows wait for COMMIT");
    assert_eq!(seen_by_another(Engine::MySql, "jnana_console_t").await, "0", "hidden before COMMIT");
    exec(&t, &mut c, "COMMIT;", None).await;
    assert_eq!(seen_by_another(Engine::MySql, "jnana_console_t").await, "2", "visible after COMMIT");
    exec(&t, &mut c, "DELETE FROM jnana_console_t;", None).await;
    exec(&t, &mut c, "ROLLBACK;", None).await;
    assert_eq!(seen_by_another(Engine::MySql, "jnana_console_t").await, "2", "gone after ROLLBACK");
    let out = exec(&t, &mut c, "SELECT * FROM jnana_console_t WHERE id = 2\\G", None).await;
    has(&out, "*************************** 1. row ***************************");
    has(&out, "  name: b, c");
    has(&out, "amount: NULL");
    has(&out, "1 row in set");
    let out = exec(&t, &mut c, "SELECT id, amount FROM jnana_console_t ORDER BY id;", None).await;
    has(&out, "| id | amount |");
    has(&out, "|  1 |   1.50 |");
    has(&out, "2 rows in set");
    let out = exec(&t, &mut c, "status", None).await;
    has(&out, "Connection id:");
    has(&out, "Current database:       shop");
    exec(&t, &mut c, "warnings", None).await;
    let out = exec(&t, &mut c, "SELECT CAST('x' AS SIGNED);", None).await;
    has(&out, "Warning (Code 1292)");
    // The server's list outlives statements that use no tables: only a
    // statement whose packets count warnings shows them (as the client).
    let out = exec(&t, &mut c, "SELECT 7 AS seven;", None).await;
    assert!(!out.contains("Warning"), "an old warning repeated:\n{out}");
    exec(&t, &mut c, "selec 1;", None).await;
    let out = exec(&t, &mut c, "SELECT NULL AS n, '' AS e, 'x' AS x;", None).await;
    assert!(!out.contains("1064"), "an old error repeated:\n{out}");
    // Two statements before another delimiter: two result sets.
    exec(&t, &mut c, "delimiter //", None).await;
    let out = exec(&t, &mut c, "select 1 as a; select 2 as b //", None).await;
    has(&out, "| a |");
    has(&out, "| b |");
    assert_eq!(out.matches("1 row in set").count(), 2, "{out}");
    assert!(out.find("| a |") < out.find("| b |"), "out of order:\n{out}");
    // A group stops at its first error, as the server does: the error,
    // with nothing after it.
    let out = exec(&t, &mut c, "select 1 as a; select bad; select 2 as b //", None).await;
    has(&out, "| a |");
    has(&out, "ERROR 1054");
    assert!(!out.contains("| b |"), "ran past the error:\n{out}");
    assert!(out.trim_end().lines().last().is_some_and(|l| l.contains("ERROR 1054")), "something after the error:\n{out}");
    // A procedure that returns two result sets: each with its header and
    // count, in order, then the CALL's own Query OK.
    exec(&t, &mut c, "DROP PROCEDURE IF EXISTS jnana_two //", None).await;
    exec(&t, &mut c, "CREATE PROCEDURE jnana_two() BEGIN SELECT 1 AS a; SELECT 2 AS b, 3 AS c; END //", None).await;
    let out = exec(&t, &mut c, "CALL jnana_two() //", None).await;
    let (a, b, ok) = (out.find("| a |"), out.find("| b | c |"), out.find("Query OK, 0 rows affected"));
    assert!(a.is_some() && b.is_some() && ok.is_some(), "a result set is missing:\n{out}");
    assert!(a < b && b < ok, "out of order:\n{out}");
    assert_eq!(out.matches("1 row in set").count(), 2, "{out}");
    // Nothing is left over for the next statement.
    let out = exec(&t, &mut c, "SELECT 5 AS five //", None).await;
    assert!(!out.contains("| b |") && !out.contains("Query OK"), "an old result repeated:\n{out}");
    exec(&t, &mut c, "DROP PROCEDURE jnana_two //", None).await;
    exec(&t, &mut c, "delimiter ;", None).await;
    exec(&t, &mut c, "DROP TABLE jnana_console_t;", None).await;
    closes_on_drop(&conn, t).await;
    conn.close().await;
}

async fn oracle() {
    let (conn, t, mut c) = open(Engine::Oracle).await;
    assert_eq!(t.server_info().current_schema, "JNANA");
    exec(&t, &mut c, "ALTER SESSION SET CURRENT_SCHEMA = SYSTEM;", None).await;
    assert_eq!(t.server_info().current_schema, "SYSTEM");
    exec(&t, &mut c, "ALTER SESSION SET CURRENT_SCHEMA = JNANA;", None).await;
    assert_eq!(t.server_info().current_schema, "JNANA");
    exec(&t, &mut c, "SET SERVEROUTPUT ON", None).await;
    let out = exec(&t, &mut c, "BEGIN\n  DBMS_OUTPUT.PUT_LINE('Open exceptions: ' || 42);\nEND;\n/", None).await;
    assert_eq!(out, "Open exceptions: 42\n\nPL/SQL procedure successfully completed.");
    exec(&t, &mut c, "VARIABLE n NUMBER", None).await;
    exec(&t, &mut c, "EXEC :n := 7", None).await;
    assert_eq!(exec(&t, &mut c, "PRINT n", None).await, "         N\n----------\n         7");
    // The transaction lists the command as typed, not the bind block.
    if let Some(txn) = t.snapshot().txn {
        assert_eq!(txn.writes.to_vec().last().map(String::as_str), Some("EXEC :n := 7"));
    }
    exec(&t, &mut c, "BEGIN EXECUTE IMMEDIATE 'DROP TABLE jnana_console_t'; EXCEPTION WHEN OTHERS THEN NULL; END;\n/", None).await;
    let out = exec(&t, &mut c, "CREATE TABLE jnana_console_t (id NUMBER(10) PRIMARY KEY, name VARCHAR2(20) NOT NULL);", None).await;
    has(&out, "Table created.");
    let out = exec(&t, &mut c, "DESC jnana_console_t", None).await;
    has(&out, " Name");
    has(&out, " ID                  NOT NULL NUMBER(10)");
    has(&out, " NAME                NOT NULL VARCHAR2(20)");
    let out = exec(&t, &mut c, "LOAD jnana_console_t in.csv", Some("ID,NAME\n1,a\n2,b\n")).await;
    has(&out, "#INFO Number of rows processed: 2");
    // Jnana's LOAD inserts in the session's transaction (Oracle never
    // autocommits; SQLcl's own LOAD commits): it stays open until COMMIT.
    assert!(t.snapshot().txn.is_some(), "the loaded rows wait for COMMIT");
    assert_eq!(seen_by_another(Engine::Oracle, "jnana_console_t").await, "0", "hidden before COMMIT");
    exec(&t, &mut c, "COMMIT;", None).await;
    assert_eq!(seen_by_another(Engine::Oracle, "jnana_console_t").await, "2", "visible after COMMIT");
    exec(&t, &mut c, "DELETE FROM jnana_console_t;", None).await;
    exec(&t, &mut c, "ROLLBACK;", None).await;
    assert_eq!(seen_by_another(Engine::Oracle, "jnana_console_t").await, "2", "gone after ROLLBACK");
    let out = exec(&t, &mut c, "SELECT id, name FROM jnana_console_t ORDER BY id;", None).await;
    has(&out, "        ID NAME");
    has(&out, "---------- ----");
    has(&out, "2 rows selected.");
    // Oracle has no LIMIT: sent as FETCH FIRST, said on the result.
    let r = sql(&t, "SELECT id FROM jnana_console_t ORDER BY id LIMIT 1").await;
    assert_eq!(r.sql, "SELECT id FROM jnana_console_t ORDER BY id LIMIT 1");
    assert_eq!(r.note.as_deref(), Some("Ran as: … FETCH FIRST 1 ROWS ONLY (Oracle has no LIMIT)"));
    match &r.outcome {
        Outcome::Rows(rs) => assert_eq!(rs.row_count(), 1),
        other => panic!("LIMIT 1: {other:?}"),
    }
    assert_eq!(exec(&t, &mut c, "SHOW USER", None).await, "USER is \"JNANA\"");
    // WHENEVER SQLERROR EXIT stops and rolls back, never commits (decision 15).
    exec(&t, &mut c, "WHENEVER SQLERROR EXIT COMMIT", None).await;
    let r = sql(&t, "INSERT INTO jnana_console_t (id, name) VALUES (3, 'c')").await;
    c.observe(&r, t.snapshot().txn.is_some());
    let bad = sql(&t, "SELECT * FROM jnana_nope").await;
    assert_eq!(c.observe(&bad, t.snapshot().txn.is_some()), OnError::Stop { then: Some(EndTxn::Rollback) });
    let rb = sql(&t, "ROLLBACK").await;
    c.observe(&rb, false);
    assert_eq!(c.format(&rb, false), console::EXIT_ROLLED_BACK);
    exec(&t, &mut c, "WHENEVER SQLERROR CONTINUE", None).await;
    let out = exec(&t, &mut c, "SELECT COUNT(*) AS n FROM jnana_console_t;", None).await;
    has(&out, "         2");
    // Created with compilation errors: SQL*Plus's warning, not "created".
    exec(&t, &mut c, "CREATE OR REPLACE PROCEDURE jnana_console_bad AS BEGIN nope; END;\n/", None).await;
    let r = sql(&t, "CREATE OR REPLACE PROCEDURE jnana_console_bad AS BEGIN nope; END;").await;
    assert_eq!(r.note.as_deref(), Some("Warning: Procedure created with compilation errors."));
    assert_eq!(c.format(&r, false), "");
    let out = exec(&t, &mut c, "SHOW ERRORS", None).await;
    has(&out, "Errors for PROCEDURE JNANA_CONSOLE_BAD:");
    has(&out, "PLS-");
    exec(&t, &mut c, "DROP PROCEDURE jnana_console_bad;", None).await;
    exec(&t, &mut c, "DROP TABLE jnana_console_t;", None).await;
    // Jnana's defaults set the session's NLS formats when a terminal opens.
    let jnana = ConsoleDefaults::jnana(Engine::Oracle);
    let t2 = step("open terminal 2", conn.open_terminal(Borrower(9002), &jnana)).await.expect("open terminal 2");
    let mut c2 = Console::new_with(Engine::Oracle, &jnana);
    let out = exec(&t2, &mut c2, "SELECT value FROM nls_session_parameters WHERE parameter = 'NLS_TIMESTAMP_FORMAT';", None).await;
    has(&out, "YYYY-MM-DD HH24:MI:SS.FF");
    let out = exec(&t2, &mut c2, "SELECT value FROM nls_session_parameters WHERE parameter = 'NLS_TIMESTAMP_TZ_FORMAT';", None).await;
    has(&out, "YYYY-MM-DD HH24:MI:SS.FF TZH:TZM");
    // Timestamps print in those formats, as SQL*Plus prints them.
    let out = exec(
        &t2,
        &mut c2,
        "SELECT TIMESTAMP '2026-12-04 15:43:23.368983' AS ts, TO_TIMESTAMP_TZ('2026-12-04 18:31:49.407978 +05:30', 'YYYY-MM-DD HH24:MI:SS.FF TZH:TZM') AS tz FROM dual;",
        None,
    )
    .await;
    // FF: each column's own precision (9 for these literals).
    has(&out, "2026-12-04 15:43:23.368983000");
    has(&out, "2026-12-04 18:31:49.407978000 +05:30");
    // Live 9 Dec: SYSTIMESTAMP showed 3 digits; it has 6. A column of
    // precision 3 or 0 shows 3 or none.
    let out = exec(
        &t2,
        &mut c2,
        "SELECT SYSTIMESTAMP AS st, CAST(SYSTIMESTAMP AS TIMESTAMP(3)) AS t3, CAST(SYSTIMESTAMP AS TIMESTAMP(0)) AS t0 FROM dual;",
        None,
    )
    .await;
    let row = out.lines().find(|l| l.trim_start().starts_with("20")).unwrap_or_else(|| panic!("{out}"));
    let times: Vec<&str> = row.split_whitespace().filter(|w| w.contains(':') && !w.starts_with('+') && !w.starts_with('-')).collect();
    assert_eq!(times.len(), 3, "{row}");
    let frac = |w: &str| w.split_once('.').map_or(0, |(_, f)| f.len());
    assert_eq!((frac(times[0]), frac(times[1]), frac(times[2])), (6, 3, 0), "{row}");
    drop(t2);
    closes_on_drop(&conn, t).await;
    conn.close().await;
}

/// `\copy … to` writes every value, also when the long ones are more
/// together than one result holds; a value too large for a cell fails it
/// with a sentence.
#[test]
fn live_console_copy_out_leaves_nothing_out() {
    if !enabled() {
        return;
    }
    jnana_db::runtime().block_on(async {
        let (conn, t, _c) = open(Engine::Postgres).await;
        let format = console::DataFormat::csv();
        let copy = |query: &'static str| console::copy_out(&t, query, &format, RunRequest::default(), || Ok(Vec::new()));
        // 80 values of 1 MiB: more than a result's 64 MiB.
        let query = "SELECT repeat('x', 1048576) FROM generate_series(1, 80)";
        let (copied, text) = step("large copy", copy(query)).await.expect("copy out").ran().expect("ran");
        assert_eq!(copied.rows, 80);
        assert_eq!(text.len(), 80 * 1_048_577);
        assert!(!text.contains(&b'<'), "no stand-in");
        // More than a cell holds, of text and of bytes: written whole.
        let query = "SELECT repeat('x', 17000000), decode(repeat('AB', 2000000), 'hex')";
        let (_, text) = step("over a cell", copy(query)).await.expect("copy out").ran().expect("ran");
        assert_eq!(text.len(), 17_000_000 + 1 + 2 + 4_000_000 + 1);
        // More than an export writes of one value.
        let too_large = step("too large", copy("SELECT repeat('x', 268435457) AS big")).await;
        let said = too_large.expect_err("a value over the export's limit").to_string();
        assert!(said.starts_with("Nothing was written: column big has a value"), "{said}");
        assert!(said.contains("256 MiB"), "{said}");
        closes_on_drop(&conn, t).await;
        conn.close().await;
    });
}

#[test]
fn live_console() {
    if !enabled() {
        return;
    }
    jnana_db::runtime().block_on(async {
        postgres().await;
        mysql().await;
        if oracle_up() {
            oracle().await;
        }
    });
}

/// Live bug (9 Dec, Local Oracle): an agent terminal stayed on "Opening
/// its own connection…" when its tab reopened the session right after
/// opening it (a new name and access, so two opens back to back). Each
/// open here must finish within the test's step limit.
async fn terminal_reopens(engine: Engine) {
    let what = engine.label();
    let conn = step("connect", Connection::open(profile(engine), ActivityLog::default())).await.expect("connect");
    let agent = |read_only: bool| jnana_db::AgentSession {
        name: "jnana live test".into(),
        read_only,
        ask_writes: false,
    };
    let defaults = ConsoleDefaults::native(engine);
    // Open, then at once drop it and open again (the agent's reopen).
    let t = step("open", conn.open_terminal(Borrower(9101), &defaults)).await.expect("open");
    drop(t);
    let t = step("reopen", conn.open_terminal_for(Borrower(9101), &defaults, Some(agent(false)), None)).await.expect("reopen");
    drop(t);
    let t = step("reopen read only", conn.open_terminal_for(Borrower(9101), &defaults, Some(agent(true)), None)).await.expect("reopen");
    let r = sql(&t, if engine == Engine::Oracle { "SELECT 1 FROM dual;" } else { "SELECT 1;" }).await;
    assert!(!matches!(r.outcome, Outcome::Error(_)), "{what}: the reopened terminal runs: {r:?}");
    drop(t);
    // Two opens at once, as overlapping reopens: both finish, distinct ids.
    let (a, b) = step(
        "two opens at once",
        async {
            tokio::join!(
                conn.open_terminal_for(Borrower(9102), &defaults, Some(agent(false)), Some("Qa31Bot")),
                conn.open_terminal_for(Borrower(9103), &defaults, Some(agent(true)), None),
            )
        },
    )
    .await;
    let (a, b) = (a.expect("first"), b.expect("second"));
    assert_ne!(a.id, b.id, "{what}: two terminals, two ids");
    // An open abandoned midway (its tab reopened meanwhile) leaves nothing
    // behind and holds up nothing.
    let abandoned = tokio::time::timeout(Duration::from_millis(30), conn.open_terminal(Borrower(9104), &defaults)).await;
    drop(abandoned);
    let c = step("open after an abandoned one", conn.open_terminal(Borrower(9105), &defaults)).await.expect("open");
    assert!(c.id != a.id && c.id != b.id, "{what}");
    for t in [a, b, c] {
        closes_on_drop_any(&conn, t).await;
    }
    for _ in 0..100 {
        if conn.pool().terminals.is_empty() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert!(conn.pool().terminals.is_empty(), "{what}: every terminal closed, none left over: {:?}", conn.pool().terminals);
    conn.close().await;
}

/// Run 11b: a fresh agent terminal's first rows were credited to the MCP
/// program ("Qa31Bot client"), as the registered name came after the open.
/// With the name given to the open, the sign-in and setup rows, a catalog
/// read and the first statement all carry it; the program name stays the
/// session's key.
async fn agent_terminal_rows_carry_the_registered_name() {
    let log = ActivityLog::default();
    let conn = step("connect", Connection::open(profile(Engine::Postgres), log.clone())).await.expect("connect");
    let from = log.last_seq();
    let agent = jnana_db::AgentSession { name: "Qa31Bot client".into(), read_only: false, ask_writes: true };
    let defaults = ConsoleDefaults::native(Engine::Postgres);
    let t = step("open", conn.open_terminal_for(Borrower(9201), &defaults, Some(agent), Some("Qa31Bot"))).await.expect("open");
    let c = Console::new(Engine::Postgres);
    let list = Meta::List { kind: console::ListKind::Tables, pattern: None, verbose: false };
    step("catalog", console::describe(&t, &list, &c.formatter())).await.expect("catalog");
    let r = sql(&t, "SELECT 1").await;
    assert!(!matches!(r.outcome, Outcome::Error(_)), "{r:?}");
    let rows: Vec<_> = log.since(from).into_iter().filter(|e| e.session == Some(t.id)).collect();
    assert!(rows.iter().any(|e| e.sql.starts_with("-- connect")), "the sign-in row: {rows:#?}");
    assert!(rows.iter().any(|e| e.sql == "SELECT 1"), "the first statement: {rows:#?}");
    assert!(rows.len() >= 4, "setup, catalog and the statement: {rows:#?}");
    for e in &rows {
        let note = e.agent.as_ref().unwrap_or_else(|| panic!("no agent on {:?}", e.sql));
        assert_eq!(note.agent_name.as_deref(), Some("Qa31Bot"), "{:?}", e.sql);
        assert_eq!(&*note.name, "Qa31Bot client", "the program name stays the key: {:?}", e.sql);
    }
    closes_on_drop_any(&conn, t).await;
    conn.close().await;
}

#[test]
fn live_console_agent_terminal_rows_carry_the_registered_name() {
    if !enabled() {
        return;
    }
    jnana_db::runtime().block_on(agent_terminal_rows_carry_the_registered_name());
}

/// A TCP proxy to a local server that can go silent: once frozen it stops
/// passing bytes both ways and takes new connections without answering,
/// as a link that died without a reset (a VPN or Wi-Fi drop) looks to us.
struct Proxy {
    port: u16,
    frozen: Arc<std::sync::atomic::AtomicBool>,
    task: tokio::task::JoinHandle<()>,
}

impl Proxy {
    async fn to(upstream: u16) -> Self {
        use std::sync::atomic::Ordering::SeqCst;
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.expect("bind");
        let port = listener.local_addr().unwrap().port();
        let frozen = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let f = frozen.clone();
        let task = tokio::spawn(async move {
            loop {
                let Ok((mut client, _)) = listener.accept().await else { return };
                let f = f.clone();
                tokio::spawn(async move {
                    if f.load(SeqCst) {
                        // Held open, never answered.
                        tokio::time::sleep(Duration::from_secs(600)).await;
                        drop(client);
                        return;
                    }
                    let Ok(mut server) = tokio::net::TcpStream::connect(("127.0.0.1", upstream)).await else { return };
                    let (mut cr, mut cw) = client.split();
                    let (mut sr, mut sw) = server.split();
                    let up = async {
                        let mut buf = vec![0u8; 16 * 1024];
                        loop {
                            use tokio::io::{AsyncReadExt, AsyncWriteExt};
                            let n = match cr.read(&mut buf).await {
                                Ok(0) | Err(_) => return,
                                Ok(n) => n,
                            };
                            while f.load(SeqCst) {
                                tokio::time::sleep(Duration::from_millis(50)).await;
                            }
                            if sw.write_all(&buf[..n]).await.is_err() {
                                return;
                            }
                        }
                    };
                    let down = async {
                        let mut buf = vec![0u8; 16 * 1024];
                        loop {
                            use tokio::io::{AsyncReadExt, AsyncWriteExt};
                            let n = match sr.read(&mut buf).await {
                                Ok(0) | Err(_) => return,
                                Ok(n) => n,
                            };
                            while f.load(SeqCst) {
                                tokio::time::sleep(Duration::from_millis(50)).await;
                            }
                            if cw.write_all(&buf[..n]).await.is_err() {
                                return;
                            }
                        }
                    };
                    tokio::select! { () = up => {}, () = down => {} }
                });
            }
        });
        Self { port, frozen, task }
    }

    fn freeze(&self) {
        self.frozen.store(true, std::sync::atomic::Ordering::SeqCst);
    }
}

impl Drop for Proxy {
    fn drop(&mut self) {
        self.task.abort();
    }
}

/// Run 11b, stuck terminal: a statement on a link that went silent. Esc
/// can't reach the server (its cancel goes the same dead way), so after
/// the cancel's delivery limit the run stops waiting: the terminal is free
/// at once, the outcome is unknown and said so, and the session is lost.
/// Also: a statement whose server session is killed ends as lost, with
/// "may or may not have run".
async fn dead_link_frees_the_terminal() {
    // Killed server session: the driver hears it at once.
    let (conn, t, _c) = open(Engine::Postgres).await;
    let pid: i32 = t.server_info().session_id.parse().expect("pid");
    let (h, d) = t.start_console_typed("SELECT pg_sleep(30)", None, 100, RunRequest::default());
    tokio::time::sleep(Duration::from_millis(500)).await;
    let killer = step("killer", Connection::open(profile(Engine::Postgres), ActivityLog::default())).await.expect("killer");
    let kt = step("killer terminal", killer.open_terminal(Borrower(9301), &ConsoleDefaults::native(Engine::Postgres))).await.expect("open");
    sql(&kt, &format!("SELECT pg_terminate_backend({pid})")).await;
    let r = step("killed", d).await.expect("run").ran().expect("ran");
    drop(h);
    match &r.outcome {
        Outcome::Unknown(e) => assert!(e.contains("was lost while the statement ran: it may or may not have run"), "{e}"),
        other => panic!("killed: {other:?}"),
    }
    drop(kt);
    killer.close().await;
    drop(t);
    conn.close().await;

    // A link gone silent: Esc frees the terminal within the cancel's limit.
    let proxy = Proxy::to(5432).await;
    let mut p = profile(Engine::Postgres);
    p.host = "127.0.0.1".into();
    p.port = proxy.port;
    let conn = step("connect via proxy", Connection::open(p, ActivityLog::default())).await.expect("connect");
    let t = step("open via proxy", conn.open_terminal(Borrower(9302), &ConsoleDefaults::native(Engine::Postgres))).await.expect("open");
    let (h, d) = t.start_console_typed("SELECT pg_sleep(60)", None, 100, RunRequest::default());
    tokio::time::sleep(Duration::from_millis(500)).await;
    proxy.freeze();
    let pressed = std::time::Instant::now();
    let canceller = h.canceller();
    tokio::spawn(async move {
        let _ = canceller.cancel().await;
    });
    let r = tokio::time::timeout(Duration::from_secs(10), d).await.expect("freed within 10 s of Esc").expect("run").ran().expect("ran");
    let waited = pressed.elapsed();
    drop(h);
    assert!(waited < Duration::from_secs(8), "freed {waited:?} after Esc");
    match &r.outcome {
        Outcome::Unknown(e) => assert!(e.contains("No longer waiting") && e.contains("may or may not have run"), "{e}"),
        other => panic!("silent link: {other:?}"),
    }
    eprintln!("silent link: freed {waited:?} after Esc");
    drop(t);
    tokio::time::timeout(Duration::from_secs(10), conn.close()).await.ok();
}

/// Run 12 (defect 1): an idle terminal whose server session is killed is
/// marked lost within about a second (the upkeep's TCP-state check), not
/// on its next use or keep-alive ping 60 s later. Nothing is sent to find
/// out.
///
/// Which mechanism notices a loss depends on the session's state; keep
/// both:
/// - idle (this test): the upkeep's link check (`watch_link`), ~1 s;
/// - a statement in flight (`commit_in_flight_when_the_session_dies`,
///   `dead_link_frees_the_terminal`): that statement's own `send()`. The
///   link check deliberately skips a session with a statement in flight,
///   so it can never report a COMMIT that landed (or may have) as rolled
///   back. Don't remove that guard to make detection "faster".
async fn idle_session_loss_noticed_at_once(engine: Engine) {
    let what = engine.label();
    let (conn, t, _c) = open(engine).await;
    let id = t.server_info().session_id.clone();
    let killer = step("killer", Connection::open(profile(engine), ActivityLog::default())).await.expect("killer");
    let kt = step("killer terminal", killer.open_terminal(Borrower(9401), &ConsoleDefaults::native(engine))).await.expect("open");
    // Idle: nothing runs on the terminal's session from here on, and its
    // upkeep has ticked at least once.
    tokio::time::sleep(Duration::from_millis(1500)).await;
    assert_eq!(t.snapshot().link, jnana_db::Link::Connected, "{what}: connected before the kill");
    let kill = match engine {
        Engine::Postgres => format!("SELECT pg_terminate_backend({id})"),
        Engine::MySql => format!("KILL {id}"),
        Engine::Oracle => format!("ALTER SYSTEM KILL SESSION '{id}' IMMEDIATE"),
    };
    let killed = std::time::Instant::now();
    let r = sql(&kt, &kill).await;
    assert!(!matches!(r.outcome, Outcome::Error(_)), "{what}: {r:?}");
    let mut noticed = None;
    for _ in 0..100 {
        if t.snapshot().link == jnana_db::Link::Lost {
            noticed = Some(killed.elapsed());
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    let noticed = noticed.unwrap_or_else(|| panic!("{what}: still {:?} 5 s after the kill", t.snapshot().link));
    eprintln!("{what}: idle session's loss noticed {noticed:?} after the kill");
    assert!(noticed < Duration::from_secs(3), "{what}: {noticed:?}");
    drop(kt);
    killer.close().await;
    drop(t);
    tokio::time::timeout(Duration::from_secs(10), conn.close()).await.ok();
}

#[test]
fn live_console_idle_session_loss_noticed_at_once() {
    if !enabled() {
        return;
    }
    jnana_db::runtime().block_on(async {
        idle_session_loss_noticed_at_once(Engine::Postgres).await;
        idle_session_loss_noticed_at_once(Engine::MySql).await;
        if oracle_up() {
            idle_session_loss_noticed_at_once(Engine::Oracle).await;
        }
    });
}

/// Phase 23 (QA question): the session dies while a COMMIT is on the wire.
/// The COMMIT is held on the server by a deferred constraint trigger that
/// sleeps; the server session is killed meanwhile. Whether the server
/// committed or not, Jnana can't know: the transaction's outcome is
/// unknown (`TxnOutcomeUnknown`), never `TxnRolledBack`, and nothing of it
/// is shown as committed either. The statement's own `send()` reports the
/// loss (the link check skips a session with a statement in flight).
async fn commit_in_flight_when_the_session_dies() {
    use jnana_db::SessionEvent;
    let (conn, t, _c) = open(Engine::Postgres).await;
    let pid: i32 = t.server_info().session_id.parse().expect("pid");
    for s in [
        "CREATE TEMP TABLE jnana_slow_commit (id int)",
        "CREATE FUNCTION pg_temp.jnana_slow() RETURNS trigger LANGUAGE plpgsql AS $$ BEGIN PERFORM pg_sleep(5); RETURN NULL; END $$",
        "CREATE CONSTRAINT TRIGGER jnana_slow AFTER INSERT ON jnana_slow_commit DEFERRABLE INITIALLY DEFERRED FOR EACH ROW EXECUTE FUNCTION pg_temp.jnana_slow()",
        "INSERT INTO jnana_slow_commit VALUES (1)",
    ] {
        let r = sql(&t, s).await;
        assert!(!matches!(r.outcome, Outcome::Error(_)), "{s}: {r:?}");
    }
    // One transaction: the setup's writes opened it, waiting for COMMIT.
    let txn = t.snapshot().txn.expect("a transaction is open").id;
    let mut events = t.events();
    let (h, d) = t.start_console_typed("COMMIT", None, 100, RunRequest::default());
    // The COMMIT now waits in the deferred trigger's sleep.
    tokio::time::sleep(Duration::from_millis(1500)).await;
    assert_eq!(t.snapshot().link, jnana_db::Link::Connected, "the link check left the running COMMIT alone");
    let killer = step("killer", Connection::open(profile(Engine::Postgres), ActivityLog::default())).await.expect("killer");
    let kt = step("killer terminal", killer.open_terminal(Borrower(9501), &ConsoleDefaults::native(Engine::Postgres))).await.expect("open");
    sql(&kt, &format!("SELECT pg_terminate_backend({pid})")).await;
    let r = step("commit lost", d).await.expect("run").ran().expect("ran");
    drop(h);
    assert!(matches!(r.outcome, Outcome::Unknown(_)), "the COMMIT's outcome: {:?}", r.outcome);
    let mut seen = Vec::new();
    while let Some(e) = events.try_recv() {
        seen.push(e);
    }
    assert!(!seen.iter().any(|e| matches!(e, SessionEvent::TxnRolledBack { .. } | SessionEvent::TxnCommitted(_))), "{seen:?}");
    assert!(
        seen.iter().any(|e| matches!(e, SessionEvent::TxnOutcomeUnknown { txn: t, statement, .. } if t.id == txn && statement == "COMMIT")),
        "{seen:?}"
    );
    assert!(seen.iter().any(|e| matches!(e, SessionEvent::SessionLost { .. })), "{seen:?}");
    drop(kt);
    killer.close().await;
    drop(t);
    tokio::time::timeout(Duration::from_secs(10), conn.close()).await.ok();
}

#[test]
fn live_console_commit_in_flight_when_the_session_dies() {
    if !enabled() {
        return;
    }
    jnana_db::runtime().block_on(commit_in_flight_when_the_session_dies());
}

#[test]
fn live_console_dead_link_frees_the_terminal() {
    if !enabled() {
        return;
    }
    jnana_db::runtime().block_on(dead_link_frees_the_terminal());
}

/// Drops `t`; its connection leaves the pool's terminals.
async fn closes_on_drop_any(conn: &Connection, t: TerminalSession) {
    let id = t.id;
    drop(t);
    for _ in 0..100 {
        if !conn.pool().terminals.iter().any(|x| x.session == id) {
            return;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    panic!("terminal {id} stayed open");
}

#[test]
fn live_console_terminal_reopens() {
    if !enabled() {
        return;
    }
    jnana_db::runtime().block_on(async {
        terminal_reopens(Engine::Postgres).await;
        terminal_reopens(Engine::MySql).await;
        if oracle_up() {
            terminal_reopens(Engine::Oracle).await;
        }
    });
}

/// Whether `sql` ran without an error on `t`.
async fn runs(t: &TerminalSession, text: &str) -> bool {
    !matches!(sql(t, text).await.outcome, Outcome::Error(_))
}

/// The local MariaDB user without the PROCESS privilege: `jnana` itself
/// when it lacks it (the usual grant), else `jnana_noproc` (created here
/// when `jnana` may, or by `dev/seed_mysql_noprocess.sql`). `None`: none
/// to test with (said on stderr).
async fn mysql_user_without_process() -> Option<ConnectionProfile> {
    let (conn, t, _) = open(Engine::MySql).await;
    let jnana_has_process = runs(&t, "SELECT COUNT(*) FROM information_schema.innodb_trx;").await;
    let user = if !jnana_has_process {
        Some("jnana")
    } else {
        let made = runs(&t, "CREATE USER IF NOT EXISTS 'jnana_noproc'@'%' IDENTIFIED BY 'jnana';").await
            && runs(&t, "GRANT ALL PRIVILEGES ON shop.* TO 'jnana_noproc'@'%';").await;
        if !made {
            eprintln!("skipped: jnana has PROCESS and may not create jnana_noproc (run dev/seed_mysql_noprocess.sql as root)");
        }
        made.then_some("jnana_noproc")
    };
    closes_on_drop(&conn, t).await;
    conn.close().await;
    user.map(|u| {
        let mut p = profile(Engine::MySql);
        p.user = u.into();
        p
    })
}

/// Live bug (MariaDB 11.4, a user without PROCESS): `DROP TABLE IF EXISTS`
/// of a missing table showed the transaction check's 1227 "Access denied;
/// you need ... PROCESS" as its warning. Jnana's follow-up queries need no
/// privilege beyond the user's own statement, and the warnings line shows
/// the statement's own note.
async fn mysql_without_process() {
    let Some(p) = mysql_user_without_process().await else { return };
    let (conn, t, mut c) = open_as(p).await;
    assert!(!runs(&t, "SELECT COUNT(*) FROM information_schema.innodb_trx;").await, "the user lacks PROCESS");
    exec(&t, &mut c, "warnings", None).await;
    let out = exec(&t, &mut c, "DROP TABLE IF EXISTS jnana_noproc_missing;", None).await;
    has(&out, "Query OK, 0 rows affected, 1 warning");
    has(&out, "Note (Code 1051): Unknown table");
    assert!(!out.contains("1227") && !out.contains("PROCESS"), "a probe's error shown as the statement's:\n{out}");
    // The transaction check still works (MariaDB's @@in_transaction):
    // a raw commit; closes what the session counted.
    exec(&t, &mut c, "DROP TABLE IF EXISTS jnana_noproc_t;", None).await;
    exec(&t, &mut c, "CREATE TABLE jnana_noproc_t (id int PRIMARY KEY);", None).await;
    exec(&t, &mut c, "START TRANSACTION;", None).await;
    let out = exec(&t, &mut c, "INSERT INTO jnana_noproc_t VALUES (1);", None).await;
    assert!(!out.contains("1227") && !out.contains("PROCESS"), "{out}");
    assert!(t.snapshot().txn.is_some(), "open after the INSERT");
    exec(&t, &mut c, "commit;", None).await;
    assert!(t.snapshot().txn.is_none(), "closed by the raw commit");
    // A later warning still shows its own text.
    let out = exec(&t, &mut c, "SELECT CAST('x' AS SIGNED);", None).await;
    has(&out, "Warning (Code 1292)");
    assert!(!out.contains("1227"), "{out}");
    exec(&t, &mut c, "DROP TABLE jnana_noproc_t;", None).await;
    closes_on_drop(&conn, t).await;
    conn.close().await;
}

#[test]
fn live_console_mysql_without_process() {
    if !enabled() {
        return;
    }
    jnana_db::runtime().block_on(mysql_without_process());
}

/// A Postgres enum (and any type the database defines) is named by its
/// schema and name, never "?": read with the session's type list, and for
/// a type created after connecting, looked up after that result's rows.
/// Needs the lab data (dev/seed_lab_postgres.sql).
async fn postgres_user_type_names() {
    let (conn, t, _c) = open(Engine::Postgres).await;
    let columns = |r: &StatementResult| match &r.outcome {
        Outcome::Rows(rs) => rs.columns.iter().map(|c| (c.type_name.clone(), c.kind)).collect::<Vec<_>>(),
        other => panic!("{}: {other:?}", r.sql),
    };
    use jnana_db::ValueKind::{Other, Text};
    let r = sql(&t, "select count(*) from pg_tables where schemaname = 'lab' and tablename in ('catalog_items', 'suppliers')").await;
    let lab = matches!(&r.outcome, Outcome::Rows(rs) if rs.cell(0, 0) == Some("2"));
    if lab {
        let r = sql(&t, "select category, array[category] as cats from lab.catalog_items limit 3").await;
        assert_eq!(columns(&r), [("lab.item_category".to_string(), Text), ("lab.item_category[]".to_string(), Other)]);
        let r = sql(&t, "select category from lab.catalog_items where false").await;
        assert_eq!(columns(&r), [("lab.item_category".to_string(), Text)], "zero rows");
    } else {
        eprintln!("skipped the lab types: they need the lab seed (dev/seed_lab_postgres.sql).");
    }
    // Created after the session read its list: named in this very result.
    sql(&t, "create type pg_temp.jnana_live_mood as enum ('calm', 'busy')").await;
    sql(&t, "COMMIT").await;
    let r = sql(&t, "select 'calm'::pg_temp.jnana_live_mood as mood").await;
    let (name, kind) = columns(&r).remove(0);
    assert!(name.starts_with("pg_temp_") && name.ends_with(".jnana_live_mood") && kind == Text, "{name} {kind:?}");
    // A table's row type, looked up the same way.
    if lab {
        let r = sql(&t, "select s from lab.suppliers s limit 1").await;
        assert_eq!(columns(&r), [("lab.suppliers".to_string(), Other)]);
    }
    closes_on_drop(&conn, t).await;
    conn.close().await;
}

#[test]
fn live_console_postgres_user_type_names() {
    if !enabled() {
        return;
    }
    jnana_db::runtime().block_on(postgres_user_type_names());
}

/// Phase 14 acceptance: several statements on one line each go to Oracle
/// alone (they went as one statement and failed with ORA-03405).
async fn oracle_one_line_statements() {
    let (conn, t, mut c) = open(Engine::Oracle).await;
    exec(&t, &mut c, "BEGIN EXECUTE IMMEDIATE 'DROP TABLE jnana_accept_line'; EXCEPTION WHEN OTHERS THEN NULL; END;\n/", None).await;
    let out = exec(&t, &mut c, "CREATE TABLE jnana_accept_line (id NUMBER(10) PRIMARY KEY, name VARCHAR2(20));", None).await;
    has(&out, "Table created.");
    let line = "INSERT INTO jnana_accept_line VALUES (1, 'one'); INSERT INTO jnana_accept_line VALUES (2, 'two'); INSERT INTO jnana_accept_line VALUES (3, 'three'); COMMIT;";
    let steps: Vec<Step> = Console::new(Engine::Oracle).parse(line);
    assert_eq!(steps.len(), 4, "{steps:?}");
    let out = exec(&t, &mut c, line, None).await;
    assert_eq!(out.matches("1 row created.").count(), 3, "{out}");
    has(&out, "Commit complete.");
    assert!(!out.contains("ORA-"), "{out}");
    assert!(t.snapshot().txn.is_none(), "the COMMIT on the line ended the transaction");
    let out = exec(&t, &mut c, "SELECT COUNT(*) AS n FROM jnana_accept_line;", None).await;
    has(&out, "         3");
    exec(&t, &mut c, "DROP TABLE jnana_accept_line PURGE;", None).await;
    closes_on_drop(&conn, t).await;
    conn.close().await;
}

#[test]
fn live_console_oracle_one_line() {
    if !enabled() || !oracle_up() {
        return;
    }
    jnana_db::runtime().block_on(oracle_one_line_statements());
}
