//! Live test (Oracle): grid edits whose bound values are longer than one
//! length byte says, alone, two in a row, and before a short one, as an
//! insert, an update and a key. Run with `JNANA_LIVE_TESTS=1`.

use std::time::Duration;

use jnana_db::sql::{EditColumn, RowChange, TableRef, edit_plan};
use jnana_db::{ActivityLog, Connection, ConnectionProfile, Engine, Gated, Outcome, RunRequest, SessionId, UserSession};

const STEP: Duration = Duration::from_secs(60);

fn up() -> bool {
    let on = std::env::var("JNANA_LIVE_TESTS").is_ok_and(|v| v == "1");
    let up = on && std::net::TcpStream::connect_timeout(&"127.0.0.1:1521".parse().unwrap(), Duration::from_secs(1)).is_ok();
    if !up {
        eprintln!("skipped: set JNANA_LIVE_TESTS=1 and start Oracle on localhost:1521");
    }
    up
}

/// One statement through the gate, confirming when asked, then committed: its
/// rows' cells.
async fn run(s: &std::sync::Arc<UserSession>, sql: &str) -> Vec<Option<String>> {
    let mut request = RunRequest::default();
    let results = loop {
        let (handle, done) = s.start_script(sql, 100, request);
        let answer = tokio::time::timeout(STEP, done).await.expect("no answer").expect("run");
        drop(handle);
        match answer {
            Gated::Ran(results) => break results,
            Gated::NeedsConfirmation(c) => request = RunRequest::with_token(Some(c.token)),
            Gated::Refused(r) => panic!("{sql}: refused {r:?}"),
        }
    };
    let cells = match results.into_iter().next().expect("a result").outcome {
        Outcome::Rows(rs) => rs.cells.iter().map(|c| c.as_deref().map(str::to_string)).collect(),
        Outcome::Affected(_) => Vec::new(),
        other => panic!("{sql}: {other:?}"),
    };
    if let Some(txn) = s.snapshot().txn {
        s.commit(txn.id).await.expect("commit");
    }
    cells
}

/// `changes` as the grid makes them, committed.
async fn edit(s: &std::sync::Arc<UserSession>, columns: &[EditColumn], keys: &[usize], changes: &[RowChange]) {
    let table = TableRef::new("JNANA", "JNANA_LONG_BINDS");
    let plan = edit_plan(Engine::Oracle, &table, columns, keys, changes).expect("plan");
    let txn = s.begin_edits(None).await.expect("begin");
    tokio::time::timeout(STEP, s.run_edits(txn, &plan, Some(1), None)).await.expect("no answer").expect("edits");
    s.commit_edits(txn, None).await.expect("commit");
}

fn long(c: char, n: usize) -> Option<String> {
    Some(std::iter::repeat_n(c, n).collect())
}

async fn all() {
    let mut p = ConnectionProfile::new(Engine::Oracle);
    p.name = "long binds".into();
    p.user = "jnana".into();
    p.password = "jnana".into();
    p.database = "FREEPDB1".into();
    let conn = tokio::time::timeout(STEP, Connection::open(p, ActivityLog::default())).await.expect("no answer").expect("connect");
    let s = conn.session(SessionId::FIRST).expect("the first session is open");
    let _ = run(&s, "BEGIN EXECUTE IMMEDIATE 'DROP TABLE jnana_long_binds PURGE'; EXCEPTION WHEN OTHERS THEN NULL; END;").await;
    run(&s, "CREATE TABLE jnana_long_binds (id NUMBER PRIMARY KEY, a VARCHAR2(4000), c CLOB, d CLOB, r RAW(2000), b VARCHAR2(10))").await;
    let column = |name: &str, type_name: &str| EditColumn::new(name, type_name, None);
    let columns = [
        column("ID", "NUMBER"),
        column("A", "VARCHAR2"),
        column("C", "CLOB"),
        column("D", "CLOB"),
        column("R", "RAW"),
        column("B", "VARCHAR2"),
    ];
    let read = "SELECT a, c, d, RAWTOHEX(r), b FROM jnana_long_binds WHERE id = 1";

    // Two long values in one row, and long ones before a short one.
    let values = [long('a', 4000), long('c', 100_000), long('d', 32_767), long('A', 4000), Some("z".to_string())];
    let mut inserted = vec![(0, Some("1".to_string()))];
    inserted.extend(values.iter().cloned().enumerate().map(|(i, v)| (i + 1, v)));
    edit(&s, &columns, &[0], &[RowChange::Insert { values: inserted }]).await;
    assert_eq!(run(&s, read).await, values);

    for n in [253, 1000, 4000] {
        let values = [long('e', n), long('f', n), long('g', 5), long('B', 506), long('y', 1)];
        let set = values.iter().cloned().enumerate().map(|(i, v)| (i + 1, v)).collect();
        edit(&s, &columns, &[0], &[RowChange::Update { key: vec![Some("1".into())], values: set }]).await;
        assert_eq!(run(&s, read).await, values, "{n}");
        // Found again by the long value itself, before the short one.
        let key = vec![values[0].clone(), Some("1".into())];
        edit(&s, &columns, &[1, 0], &[RowChange::Update { key, values: vec![(5, Some("k".into()))] }]).await;
        assert_eq!(run(&s, "SELECT b FROM jnana_long_binds WHERE id = 1").await, [Some("k".to_string())], "{n}");
    }
    // A BLOB's bytes past 16,383 (32,767 characters of hex), and numbers with
    // an odd count of zeros after the point.
    let _ = run(&s, "BEGIN EXECUTE IMMEDIATE 'DROP TABLE jnana_long_blob PURGE'; EXCEPTION WHEN OTHERS THEN NULL; END;").await;
    run(&s, "CREATE TABLE jnana_long_blob (id NUMBER PRIMARY KEY, e BLOB, n NUMBER)").await;
    let table = TableRef::new("JNANA", "JNANA_LONG_BLOB");
    let columns = [column("ID", "NUMBER"), column("E", "BLOB"), column("N", "NUMBER")];
    let values = vec![(0, Some("1".to_string())), (1, long('A', 2 * 100_000)), (2, Some("0.05".to_string()))];
    let plan = edit_plan(Engine::Oracle, &table, &columns, &[0], &[RowChange::Insert { values }]).expect("plan");
    let txn = s.begin_edits(None).await.expect("begin");
    tokio::time::timeout(STEP, s.run_edits(txn, &plan, Some(1), None)).await.expect("no answer").expect("edits");
    s.commit_edits(txn, None).await.expect("commit");
    let stored = run(&s, "SELECT DBMS_LOB.GETLENGTH(e), TO_CHAR(n, 'FM0.0000') FROM jnana_long_blob").await;
    assert_eq!(stored, [Some("100000".to_string()), Some("0.0500".to_string())]);
    run(&s, "DROP TABLE jnana_long_blob PURGE").await;
    run(&s, "DROP TABLE jnana_long_binds PURGE").await;
    conn.close().await;
}

#[test]
fn live_oracle_edits_with_long_values() {
    if up() {
        jnana_db::runtime().block_on(all());
    }
}
