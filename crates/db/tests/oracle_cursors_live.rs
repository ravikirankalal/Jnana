//! Live test (Oracle): a session that runs each kind of statement a thousand
//! times keeps no cursor for it (the vendored oracle-rs's patch 53). Left
//! open, the session failed with ORA-01000 after `open_cursors` of them (300
//! by default). Run with `JNANA_LIVE_TESTS=1`. The count is of the session's
//! `opened cursors current`, where the user may read it.
//!
//! Not here: the request that closes a cursor (`vendor/oracle-rs`).

use std::time::Duration;

use oracle_rs::{BindParam, Config, Connection, OracleType};

const STEP: Duration = Duration::from_secs(60);
const ROUNDS: usize = 1_000;

fn up() -> bool {
    let on = std::env::var("JNANA_LIVE_TESTS").is_ok_and(|v| v == "1");
    let up = on && std::net::TcpStream::connect_timeout(&"127.0.0.1:1521".parse().unwrap(), Duration::from_secs(1)).is_ok();
    if !up {
        eprintln!("skipped: set JNANA_LIVE_TESTS=1 and start Oracle on localhost:1521");
    }
    up
}

/// The answer within [`STEP`]; an error of the server's is an answer, unless
/// it says the cursors ran out.
async fn step<T>(what: &str, work: impl std::future::Future<Output = oracle_rs::Result<T>>) -> Option<T> {
    match tokio::time::timeout(STEP, work).await {
        Ok(Ok(done)) => Some(done),
        Ok(Err(oracle_rs::Error::OracleError { code, message })) => {
            assert_ne!(code, 1000, "{what}: {message}");
            None
        }
        Ok(Err(e)) => panic!("{what}: {e}"),
        Err(_) => panic!("{what}: no answer within {} s", STEP.as_secs()),
    }
}

async fn open_cursors(conn: &Connection) -> Option<i64> {
    let sql = "SELECT s.value FROM v$mystat s JOIN v$statname n ON n.statistic# = s.statistic# WHERE n.name = 'opened cursors current'";
    let rows = step("count", conn.query(sql, &[])).await?.rows;
    rows.first().and_then(|r| r.get(0)).and_then(|v| v.to_string().parse().ok())
}

/// One statement of a kind, its cursor given up as Jnana's driver does.
async fn round(conn: &Connection, kind: &str) {
    const MANY: &str = "SELECT LEVEL FROM dual CONNECT BY LEVEL <= 500";
    match kind {
        "dml" => drop(step(kind, conn.execute("UPDATE jn_cursors SET a = a", &[])).await),
        "query" => drop(step(kind, conn.query("SELECT a FROM jn_cursors", &[])).await),
        "cut at the limit" => {
            if let Some(result) = step(kind, conn.query(MANY, &[])).await {
                assert!(result.has_more_rows);
                conn.release_cursor(result.cursor_id).await;
            }
        }
        "fetched to the end" => {
            let Some(mut result) = step(kind, conn.query(MANY, &[])).await else { return };
            let (cursor, columns) = (result.cursor_id, result.columns.clone());
            while result.has_more_rows {
                let Some(next) = step(kind, conn.fetch_more(cursor, &columns, 500)).await else { return };
                result = next;
            }
        }
        // As DBMS_OUTPUT is read after a statement.
        "block with OUT values" => {
            let out = [BindParam::output(OracleType::Number, 22)];
            drop(step(kind, conn.execute_plsql("BEGIN :1 := 1; END;", &out)).await);
        }
        "block that fails" => {
            drop(step(kind, conn.execute_plsql("BEGIN RAISE_APPLICATION_ERROR(-20001, 'x'); END;", &[])).await)
        }
        "parse error" => drop(step(kind, conn.execute("SELECT * FROM jn_no_such_table", &[])).await),
        "runtime error" => drop(step(kind, conn.query("SELECT 1 / 0 FROM dual", &[])).await),
        "implicit result left unread" => {
            let block = "DECLARE c SYS_REFCURSOR; BEGIN OPEN c FOR SELECT 1 FROM dual; DBMS_SQL.RETURN_RESULT(c); END;";
            drop(step(kind, conn.execute(block, &[])).await);
            for set in conn.take_implicit_results() {
                conn.release_cursor(set.cursor_id).await;
            }
        }
        "returning" => {
            let out = [BindParam::output(OracleType::Number, 22)];
            drop(step(kind, conn.execute_plsql("BEGIN UPDATE jn_cursors SET a = a RETURNING a INTO :1; END;", &out)).await);
        }
        "explain plan" => drop(step(kind, conn.execute("EXPLAIN PLAN FOR SELECT a FROM jn_cursors", &[])).await),
        "a LOB's one row" => {
            let sql = "SELECT TO_CLOB('x') FROM dual";
            if let Some(result) = step(kind, conn.query(sql, &[])).await
                && result.has_more_rows
            {
                conn.release_cursor(result.cursor_id).await;
            }
        }
        "ping" => {
            let _ = step(kind, conn.ping()).await;
        }
        other => unreachable!("{other}"),
    }
}

#[test]
fn a_thousand_of_each_kind_leave_no_cursor_open() {
    if !up() {
        return;
    }
    jnana_db::runtime().block_on(async {
        // No statement cache, as the app connects.
        let config = Config::new("localhost", 1521, "FREEPDB1", "jnana", "jnana").stmtcachesize(0);
        let conn = Connection::connect_with_config(config).await.expect("connect");
        let _ = conn.execute("DROP TABLE jn_cursors PURGE", &[]).await;
        step("create", conn.execute("CREATE TABLE jn_cursors (a NUMBER)", &[])).await.expect("create");
        step("insert", conn.execute("INSERT INTO jn_cursors VALUES (1)", &[])).await.expect("insert");
        let before = open_cursors(&conn).await;
        let kinds = [
            "dml",
            "query",
            "cut at the limit",
            "fetched to the end",
            "block with OUT values",
            "block that fails",
            "parse error",
            "runtime error",
            "implicit result left unread",
            "returning",
            "explain plan",
            "a LOB's one row",
            "ping",
        ];
        for kind in kinds {
            for _ in 0..ROUNDS {
                round(&conn, kind).await;
            }
            let now = open_cursors(&conn).await;
            eprintln!("{kind}: {now:?} cursors open (at the start: {before:?})");
            if let (Some(before), Some(now)) = (before, now) {
                assert!(now <= before + 10, "{kind}: {now} cursors open, {before} at the start");
            }
        }
        let _ = step("rollback", conn.rollback()).await;
        step("drop", conn.execute("DROP TABLE jn_cursors PURGE", &[])).await;
    });
}
