//! Schema changes on the local servers (`dev/start-dbs.sh`): every change
//! read back, a failure in the middle, a lock held by another session, and a
//! MySQL `MODIFY` that loses nothing. Run with `JNANA_LIVE_TESTS=1`.
//!
//! Not here: the statements themselves, without a server (`alter.rs`).

use std::sync::Arc;
use std::time::Duration;

use jnana_db::{
    ActivityLog, ApplyOutcome, ApplyReport, Borrower, ColumnDefault, Connection, ConnectionProfile, Draft, DraftLine, Engine, Gated,
    KeyKind, Lease, MetaRequest, NewKey, Outcome, RunRequest, StepState, TableSchema,
};

const STEP: Duration = Duration::from_secs(60);

async fn step<T>(what: &str, f: impl std::future::Future<Output = T>) -> T {
    tokio::time::timeout(STEP, f).await.unwrap_or_else(|_| panic!("{what}: no answer within {STEP:?}"))
}

/// The engines whose server answers.
fn engines() -> Vec<Engine> {
    if !std::env::var("JNANA_LIVE_TESTS").is_ok_and(|v| v == "1") {
        eprintln!("skipped: set JNANA_LIVE_TESTS=1 to run live database tests");
        return Vec::new();
    }
    Engine::ALL
        .into_iter()
        .filter(|e| {
            let at = std::net::SocketAddr::from(([127, 0, 0, 1], e.default_port()));
            let up = std::net::TcpStream::connect_timeout(&at, Duration::from_secs(1)).is_ok();
            if !up {
                eprintln!("skipped: {} is not running", e.label());
            }
            up
        })
        .collect()
}

fn profile(engine: Engine) -> ConnectionProfile {
    let mut p = ConnectionProfile::new(engine);
    p.name = format!("live alter {}", engine.label());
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

fn schema(engine: Engine) -> &'static str {
    match engine {
        Engine::Postgres => "public",
        Engine::MySql => "shop",
        Engine::Oracle => "JNANA",
    }
}

fn n(engine: Engine, name: &str) -> String {
    if engine == Engine::Oracle { name.to_ascii_uppercase() } else { name.to_string() }
}

/// Runs a statement as typed, answering the gate with yes, and commits.
async fn sql(session: &Lease, text: &str) -> Outcome {
    let mut req = RunRequest::default();
    loop {
        let (handle, done) = session.start_script(text, 10, req);
        let gated = step(text, done).await.expect("the run ran");
        drop(handle);
        match gated {
            Gated::NeedsConfirmation(c) => req = RunRequest::with_token(Some(c.token)),
            Gated::Refused(r) => panic!("{text}: {r}"),
            Gated::Ran(mut results) => {
                if let Some(txn) = session.snapshot().txn {
                    session.commit(txn.id).await.expect("commit");
                }
                return results.remove(0).outcome;
            }
        }
    }
}

/// A fresh table: `id` (primary key), `name`, `qty`, with one row whose `qty`
/// is negative.
async fn table(session: &Lease, engine: Engine, name: &str) {
    let drop = match engine {
        Engine::Oracle => format!("DROP TABLE {name} PURGE"),
        _ => format!("DROP TABLE IF EXISTS {name}"),
    };
    sql(session, &drop).await;
    let (whole, text) = match engine {
        Engine::Oracle => ("NUMBER(10)", "VARCHAR2(20)"),
        Engine::MySql => ("int", "varchar(20)"),
        Engine::Postgres => ("integer", "character varying(20)"),
    };
    let made = sql(session, &format!("CREATE TABLE {name} (id {whole} PRIMARY KEY, name {text}, qty {whole})")).await;
    assert!(!matches!(made, Outcome::Error(_)), "{made:?}");
    sql(session, &format!("INSERT INTO {name} (id, name, qty) VALUES (1, 'a', -1)")).await;
}

async fn read(conn: &Connection, engine: Engine, name: &str) -> TableSchema {
    let ticket = conn.table_schema(schema(engine), &n(engine, name), MetaRequest { fresh: true, ..MetaRequest::now(None) });
    (*step("read the table", ticket).await.expect("the table")).clone()
}

async fn apply(conn: &Connection, session: &Lease, draft: &Draft) -> ApplyReport {
    let plan = draft.plan().expect("a plan");
    let (tx, _events) = tokio::sync::mpsc::unbounded_channel();
    let (handle, done) = conn.apply_alter(session, plan, RunRequest::default(), tx);
    let report = step("apply", done).await.expect("the run ran");
    drop(handle);
    report
}

fn line(draft: &Draft, name: &str) -> jnana_db::LineId {
    draft.columns().iter().find(|c| c.value.name.eq_ignore_ascii_case(name)).expect("the column").id
}

async fn open(engine: Engine) -> Arc<Connection> {
    step("open", Connection::open(profile(engine), ActivityLog::default())).await.expect("connect")
}

#[test]
fn live_every_change_is_made_and_read_back() {
    jnana_db::runtime().block_on(async {
        for engine in engines() {
            let conn = open(engine).await;
            let session = step("lease", conn.acquire(Borrower(1))).await.expect("a session");
            table(&session, engine, "jnana_alter_a").await;

            let mut d = Draft::of(read(&conn, engine, "jnana_alter_a").await);
            let (name, qty) = (line(&d, "name"), line(&d, "qty"));
            d.set_column_name(name, &n(engine, "title"));
            d.set_column_type(name, if engine == Engine::Oracle { "VARCHAR2(40)" } else if engine == Engine::MySql { "varchar(40)" } else { "character varying(40)" });
            d.set_column_comment(name, "What it is called");
            d.set_default(name, ColumnDefault::Expression("'none'".into()));
            d.drop_column(qty);
            let added = d.add_column();
            d.set_column_name(added, &n(engine, "note"));
            d.set_column_type(added, if engine == Engine::Oracle { "VARCHAR2(10)" } else { "varchar(10)" });
            let index = d.add_key(NewKey::Index);
            d.set_key_columns(index, &[(name, false)]);
            let check = d.add_key(NewKey::Check);
            d.set_check(check, "id > 0");

            let report = apply(&conn, &session, &d).await;
            assert_eq!(report.outcome, ApplyOutcome::Applied, "{engine:?}: {report:?}");
            assert_eq!(report.left_over, None, "{engine:?}");

            let now = read(&conn, engine, "jnana_alter_a").await;
            let names: Vec<&str> = now.columns.iter().map(|c| c.name.as_str()).collect();
            assert_eq!(names, [n(engine, "id"), n(engine, "title"), n(engine, "note")], "{engine:?}");
            let title = now.column(&n(engine, "title")).unwrap();
            assert!(title.type_sql.contains("40"), "{engine:?}: {title:?}");
            assert_eq!(title.comment.as_deref(), Some("What it is called"), "{engine:?}");
            assert!(title.default.as_deref().is_some_and(|d| d.contains("none")), "{engine:?}: {title:?}");
            assert!(now.keys.iter().any(|k| matches!(k.kind, KeyKind::Index { .. })), "{engine:?}: {:?}", now.keys);
            assert!(now.keys.iter().any(|k| matches!(k.kind, KeyKind::Check(_))), "{engine:?}: {:?}", now.keys);
            // What was read back is what was wanted: nothing is left to do.
            assert!(d.onto(now).draft.is_unchanged(), "{engine:?}");
            // The session is free again and keeps no setting of the change.
            assert_eq!(session.state_pin(), None, "{engine:?}");
        }
    });
}

#[test]
fn live_a_failure_in_the_middle_is_told_as_it_is() {
    jnana_db::runtime().block_on(async {
        for engine in engines() {
            let conn = open(engine).await;
            let session = step("lease", conn.acquire(Borrower(1))).await.expect("a session");
            table(&session, engine, "jnana_alter_b").await;

            let mut d = Draft::of(read(&conn, engine, "jnana_alter_b").await);
            let added = d.add_column();
            d.set_column_name(added, &n(engine, "extra"));
            d.set_column_type(added, if engine == Engine::Oracle { "NUMBER" } else { "int" });
            let check = d.add_key(NewKey::Check);
            d.set_check(check, "qty > 0");

            let report = apply(&conn, &session, &d).await;
            assert!(matches!(report.outcome, ApplyOutcome::Failed { step: Some(1), lock_timeout: false, .. }), "{engine:?}: {report:?}");
            assert!(matches!(report.steps[1], StepState::Failed { .. }), "{engine:?}");
            let now = read(&conn, engine, "jnana_alter_b").await;
            let there = now.column(&n(engine, "extra")).is_some();
            if engine == Engine::Postgres {
                assert_eq!(report.steps[0], StepState::Undone);
                assert!(!there, "all or nothing");
            } else {
                assert!(matches!(report.steps[0], StepState::Done { .. }), "{engine:?}");
                assert!(there, "{engine:?}: what ran stays");
                assert_eq!(d.onto(now).draft.changed_lines(), [DraftLine::Key(check)], "{engine:?}");
            }
            assert!(session.snapshot().txn.is_none(), "{engine:?}");
        }
    });
}

#[test]
fn live_a_lock_held_by_another_session_gives_up() {
    jnana_db::runtime().block_on(async {
        // Oracle doesn't obey its limit for every statement, and the wait is
        // only seen by a user who can read V$SESSION: not asserted here.
        for engine in engines().into_iter().filter(|e| *e != Engine::Oracle) {
            let conn = open(engine).await;
            let session = step("lease", conn.acquire(Borrower(1))).await.expect("a session");
            table(&session, engine, "jnana_alter_c").await;
            let mut d = Draft::of(read(&conn, engine, "jnana_alter_c").await);
            let added = d.add_column();
            d.set_column_name(added, "extra");
            d.set_column_type(added, "int");

            let other = step("lease", conn.acquire(Borrower(2))).await.expect("a second session");
            let (handle, done) = other.start_script("UPDATE jnana_alter_c SET qty = 2", 10, RunRequest::default());
            step("the other write", done).await.expect("the run ran");
            drop(handle);
            let txn = other.snapshot().txn.expect("left open").id;

            let report = apply(&conn, &session, &d).await;
            assert!(matches!(report.outcome, ApplyOutcome::Failed { lock_timeout: true, .. }), "{engine:?}: {report:?}");
            other.rollback(txn).await.expect("rollback");
            assert!(read(&conn, engine, "jnana_alter_c").await.column("extra").is_none(), "{engine:?}: nothing is lost");
            // Apply is there again.
            let report = apply(&conn, &session, &d).await;
            assert_eq!(report.outcome, ApplyOutcome::Applied, "{engine:?}: {report:?}");
        }
    });
}

#[test]
fn live_mysql_modify_loses_nothing() {
    jnana_db::runtime().block_on(async {
        for engine in engines().into_iter().filter(|e| *e == Engine::MySql) {
            let conn = open(engine).await;
            let session = step("lease", conn.acquire(Borrower(1))).await.expect("a session");
            sql(&session, "DROP TABLE IF EXISTS jnana_alter_d").await;
            let made = sql(
                &session,
                "CREATE TABLE jnana_alter_d (id int NOT NULL AUTO_INCREMENT PRIMARY KEY, \
                 code varchar(10) CHARACTER SET utf8mb4 COLLATE utf8mb4_bin NOT NULL DEFAULT 'a''b' COMMENT 'It''s a code', \
                 seen timestamp(6) NOT NULL DEFAULT CURRENT_TIMESTAMP(6) ON UPDATE CURRENT_TIMESTAMP(6), \
                 n decimal(8,2) DEFAULT 1.50, g int AS (1) VIRTUAL)",
            )
            .await;
            assert!(!matches!(made, Outcome::Error(_)), "{made:?}");
            let before = read(&conn, engine, "jnana_alter_d").await;
            assert!(before.column("g").unwrap().locked.is_some());

            let mut d = Draft::of(before.clone());
            for name in ["id", "code", "seen", "n"] {
                let id = line(&d, name);
                match name {
                    "id" => d.set_column_type(id, "bigint"),
                    "code" => d.set_column_type(id, "varchar(20)"),
                    _ => d.set_column_comment(id, "kept"),
                }
            }
            let report = apply(&conn, &session, &d).await;
            assert_eq!(report.outcome, ApplyOutcome::Applied, "{report:?}");
            let after = read(&conn, engine, "jnana_alter_d").await;
            for c in &before.columns {
                let now = after.column(&c.name).unwrap();
                assert_eq!(
                    (&now.default, now.identity, &now.collation, &now.on_update, now.nullable, &now.locked),
                    (&c.default, c.identity, &c.collation, &c.on_update, c.nullable, &c.locked),
                    "{}",
                    c.name
                );
            }
            assert_eq!(after.column("code").unwrap().comment.as_deref(), Some("It's a code"));
        }
    });
}
