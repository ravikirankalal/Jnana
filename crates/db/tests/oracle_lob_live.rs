//! Live test (Oracle): a BLOB, CLOB or NCLOB whose read ends near the end of
//! a packet reads whole, and the statement after it gets its own answer (the
//! vendored oracle-rs's patch 51). Run with `JNANA_LIVE_TESTS=1`.
//!
//! Not here: the same against canned packets, cut at every byte
//! (`vendor/oracle-rs`, `connection/tests/cuts.rs`).

use std::time::Duration;

use oracle_rs::{Config, Connection, LobData, LobValue, Value};

const STEP: Duration = Duration::from_secs(60);

fn up() -> bool {
    let on = std::env::var("JNANA_LIVE_TESTS").is_ok_and(|v| v == "1");
    let up = on && std::net::TcpStream::connect_timeout(&"127.0.0.1:1521".parse().unwrap(), Duration::from_secs(1)).is_ok();
    if !up {
        eprintln!("skipped: set JNANA_LIVE_TESTS=1 and start Oracle on localhost:1521");
    }
    up
}

async fn step<T>(what: &str, work: impl std::future::Future<Output = oracle_rs::Result<T>>) -> T {
    match tokio::time::timeout(STEP, work).await {
        Ok(Ok(done)) => done,
        Ok(Err(e)) => panic!("{what}: {e}"),
        Err(_) => panic!("{what}: no answer within {} s", STEP.as_secs()),
    }
}

/// The value of `column` of the one row, however it came: its length in the
/// LOB's own units, after checking that every unit is the one stored.
async fn read(conn: &Connection, column: &str, what: &str) -> usize {
    let rows = step(what, conn.query(&format!("SELECT {column} FROM jn_lob_edge"), &[])).await.rows;
    let value = rows.first().and_then(|r| r.get(0)).cloned().unwrap_or_else(|| panic!("{what}: no row"));
    let data = match value {
        Value::Lob(LobValue::Locator(locator)) => step(what, conn.read_lob(&locator)).await,
        Value::Lob(LobValue::Inline(bytes)) => LobData::Bytes(bytes),
        Value::String(text) => LobData::String(text),
        Value::Bytes(bytes) => LobData::Bytes(bytes.into()),
        other => panic!("{what}: {other:?}"),
    };
    match data {
        LobData::Bytes(bytes) => {
            assert!(bytes.iter().all(|&b| b == 4), "{what}: other bytes");
            bytes.len()
        }
        LobData::String(text) => {
            assert!(text.chars().all(|c| c == 'x'), "{what}: other text");
            text.chars().count()
        }
    }
}

#[test]
fn a_lob_that_ends_near_a_packets_end_reads_whole_and_so_does_what_follows() {
    if !up() {
        return;
    }
    jnana_db::runtime().block_on(async {
        // No statement cache, as the app connects.
        let config = Config::new("localhost", 1521, "FREEPDB1", "jnana", "jnana").stmtcachesize(0);
        let conn = step("connect", Connection::connect_with_config(config)).await;
        let _ = conn.execute("DROP TABLE jn_lob_edge PURGE", &[]).await;
        step("create", conn.execute("CREATE TABLE jn_lob_edge (b BLOB, c CLOB, n NCLOB)", &[])).await;
        step("insert", conn.execute("INSERT INTO jn_lob_edge VALUES (EMPTY_BLOB(), EMPTY_CLOB(), EMPTY_CLOB())", &[])).await;
        // Bytes of a BLOB; characters of a CLOB and an NCLOB, two bytes each
        // on the wire. Three 8 KB packets are about 23 610 bytes; byte 4 is
        // the error message's type.
        let blob = |n: usize| format!("UTL_RAW.COPIES(HEXTORAW('04'), {n})");
        let text = |n: usize| format!("RPAD('x', {n}, 'x')");
        let sweeps: [(&str, std::ops::RangeInclusive<usize>); 4] =
            [("b", 23_570..=23_650), ("c", 11_765..=11_845), ("c", 23_570..=23_650), ("n", 11_765..=11_845)];
        let mut next = 0;
        for (column, sizes) in sweeps {
            for n in sizes {
                let value = match column {
                    "b" => blob(n),
                    "n" => format!("TO_NCHAR({})", text(n)),
                    _ => text(n),
                };
                let kind = if column == "b" { "RAW" } else if column == "n" { "NVARCHAR2" } else { "VARCHAR2" };
                let store = format!("DECLARE v {kind}(32767) := {value}; BEGIN UPDATE jn_lob_edge SET {column} = v; END;");
                step(&store, conn.execute(&store, &[])).await;
                let what = format!("{column} of {n}");
                assert_eq!(read(&conn, column, &what).await, n, "{what}");
                next += 1;
                let rows = step(&what, conn.query(&format!("SELECT {next} FROM dual"), &[])).await.rows;
                let got = rows.first().and_then(|r| r.get(0)).map(|v| v.to_string());
                assert_eq!(got.as_deref(), Some(next.to_string().as_str()), "the statement after {what}");
            }
        }
        step("drop", conn.execute("DROP TABLE jn_lob_edge PURGE", &[])).await;
    });
}
