//! Sessions keep the server's time zone, what is shown follows a `SET` the
//! user types, and a shown time finds its row again: on the local servers
//! (`dev/start-dbs.sh`), with `JNANA_LIVE_TESTS=1`.
//!
//! Not here: Oracle, whose session has the client's zone as its own tools do.

use std::sync::Arc;
use std::time::Duration;

use jnana_db::{ActivityLog, Borrower, Connection, ConnectionProfile, Engine, Gated, Lease, Outcome, RunRequest};

const STEP: Duration = Duration::from_secs(60);

fn up(engine: Engine) -> bool {
    if !std::env::var("JNANA_LIVE_TESTS").is_ok_and(|v| v == "1") {
        eprintln!("skipped: set JNANA_LIVE_TESTS=1 to run live database tests");
        return false;
    }
    let at = std::net::SocketAddr::from(([127, 0, 0, 1], engine.default_port()));
    std::net::TcpStream::connect_timeout(&at, Duration::from_secs(1)).is_ok()
}

async fn open(engine: Engine) -> (Arc<Connection>, Lease) {
    let mut p = ConnectionProfile::new(engine);
    p.password = "jnana".into();
    p.database = "shop".into();
    match engine {
        Engine::Postgres => p.user = "postgres".into(),
        _ => {
            p.user = "jnana".into();
            p.host = "127.0.0.1".into();
        }
    }
    let conn = tokio::time::timeout(STEP, Connection::open(p, ActivityLog::default())).await.expect("in time").expect("connect");
    let session = tokio::time::timeout(STEP, conn.acquire(Borrower(1))).await.expect("in time").expect("a session");
    (conn, session)
}

/// Runs a statement as typed, answering the gate with yes, and commits.
async fn run(session: &Lease, text: &str) -> Outcome {
    let mut req = RunRequest::default();
    let outcome = loop {
        let (handle, done) = session.start_script(text, 10, req);
        let gated = tokio::time::timeout(STEP, done).await.expect("in time").expect("the run ran");
        drop(handle);
        match gated {
            Gated::NeedsConfirmation(c) => req = RunRequest::with_token(Some(c.token)),
            Gated::Refused(r) => panic!("{text}: {r}"),
            Gated::Ran(mut results) => break results.remove(0).outcome,
        }
    };
    if let Some(txn) = session.snapshot().txn {
        session.commit(txn.id).await.expect("commit");
    }
    outcome
}

/// The cells of the first row.
async fn row(session: &Lease, text: &str) -> Vec<String> {
    match run(session, text).await {
        Outcome::Rows(rs) => (0..rs.columns.len()).map(|c| rs.cell(0, c).unwrap_or_default().to_string()).collect(),
        other => panic!("{text}: {other:?}"),
    }
}

#[test]
fn live_postgres_times_follow_the_servers_zone_and_the_users() {
    if !up(Engine::Postgres) {
        return;
    }
    jnana_db::runtime().block_on(async {
        let (_conn, session) = open(Engine::Postgres).await;
        let zone = row(&session, "SELECT current_setting('TimeZone'), reset_val FROM pg_settings WHERE name = 'TimeZone'").await;
        assert_eq!(zone[0], zone[1], "Jnana sets none");

        run(&session, "SET TimeZone = 'Europe/Oslo'").await;
        let both = row(
            &session,
            "SELECT timestamptz '2026-10-25 00:30:00+00', timestamptz '2026-10-25 01:30:00+00', \
             timestamptz '2026-03-29 01:30:00+00'",
        )
        .await;
        assert_eq!(both, ["2026-10-25 02:30:00+02", "2026-10-25 02:30:00+01", "2026-03-29 03:30:00+02"]);
        run(&session, "CREATE TEMP TABLE jnana_zone (at timestamptz PRIMARY KEY, n int)").await;
        run(&session, "INSERT INTO jnana_zone VALUES ('2026-10-25 00:30:00+00', 0), ('2026-10-25 01:30:00+00', 0)").await;
        let shown = row(&session, "SELECT at FROM jnana_zone ORDER BY at DESC").await;
        let update = format!("UPDATE jnana_zone SET n = 1 WHERE at = '{}'", shown[0]);
        assert!(matches!(run(&session, &update).await, Outcome::Affected(1)), "{update}");

        run(&session, "SET TimeZone = 'Asia/Kolkata'").await;
        assert_eq!(row(&session, "SELECT timestamptz '2026-03-29 00:30:00+00'").await, ["2026-03-29 06:00:00+05:30"]);
    });
}

#[test]
fn live_mysql_times_follow_the_servers_zone_and_the_users() {
    if !up(Engine::MySql) {
        return;
    }
    jnana_db::runtime().block_on(async {
        let (_conn, session) = open(Engine::MySql).await;
        let zone = row(&session, "SELECT @@session.time_zone, @@global.time_zone").await;
        assert_eq!(zone[0], zone[1], "Jnana sets none");
        assert_eq!(row(&session, "SELECT 1 || 0, 'a' || 'b'").await[0], "1", "`||` is OR, as the server has it");

        run(&session, "DROP TABLE IF EXISTS jnana_zone").await;
        run(&session, "CREATE TABLE jnana_zone (at TIMESTAMP PRIMARY KEY, n int)").await;
        run(&session, "SET time_zone = '+05:30'").await;
        run(&session, "INSERT INTO jnana_zone VALUES ('2026-03-29 08:00:00', 0)").await;
        run(&session, "SET time_zone = '+00:00'").await;
        let shown = row(&session, "SELECT at FROM jnana_zone").await;
        assert_eq!(shown, ["2026-03-29 02:30:00"]);
        let update = format!("UPDATE jnana_zone SET n = 1 WHERE at = '{}'", shown[0]);
        assert!(matches!(run(&session, &update).await, Outcome::Affected(1)), "{update}");
        run(&session, "DROP TABLE jnana_zone").await;

        // What is typed is what runs: `2--1` is 3.
        run(&session, "DROP TABLE IF EXISTS jnana_dash").await;
        run(&session, "CREATE TABLE jnana_dash (v int)").await;
        run(&session, "INSERT INTO jnana_dash VALUES (1), (2)").await;
        assert!(matches!(run(&session, "DELETE FROM jnana_dash WHERE v = 2--1").await, Outcome::Affected(0)));
        assert!(matches!(run(&session, "UPDATE jnana_dash SET v = 10--1 WHERE v = 2").await, Outcome::Affected(1)));
        assert_eq!(row(&session, "SELECT GROUP_CONCAT(v ORDER BY v) FROM jnana_dash").await, ["1,11"]);
        run(&session, "DROP TABLE jnana_dash").await;
    });
}
