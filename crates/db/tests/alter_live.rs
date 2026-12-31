//! Schema changes on the local servers (`dev/start-dbs.sh`): every change
//! read back, a failure in the middle, a lock held by another session, and a
//! MySQL change that neither loses a definition nor alters a value; and what
//! the Table details read says of a table, its comments among it. Run with
//! `JNANA_LIVE_TESTS=1`.
//!
//! Not here: the statements themselves, without a server (`alter.rs`).

use std::sync::Arc;
use std::time::Duration;

use jnana_db::{
    ActivityLog, ApplyOutcome, ApplyReport, Borrower, ColumnDefault, Connection, ConnectionProfile, DetailsPart, Draft, DraftLine,
    Engine, Gated, KeyKind, Lease, MetaRequest, NewKey, ObjectKind, Outcome, RunRequest, StepState, TableDetails, TableSchema,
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

/// Runs `body` for every engine, each to its own end, and names those that
/// failed.
fn each<F>(engines: Vec<Engine>, body: fn(Engine) -> F)
where
    F: std::future::Future<Output = ()> + 'static,
{
    let failed: Vec<Engine> = engines
        .into_iter()
        .filter(|&engine| std::thread::spawn(move || jnana_db::runtime().block_on(body(engine))).join().is_err())
        .collect();
    assert!(failed.is_empty(), "failed on {failed:?} (each panic is above)");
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

/// Runs a statement as typed, answering the gate with yes.
async fn run(session: &Lease, text: &str) -> Outcome {
    let mut req = RunRequest::default();
    loop {
        let (handle, done) = session.start_script(text, 10, req);
        let gated = step(text, done).await.expect("the run ran");
        drop(handle);
        match gated {
            Gated::NeedsConfirmation(c) => req = RunRequest::with_token(Some(c.token)),
            Gated::Refused(r) => panic!("{text}: {r}"),
            Gated::Ran(mut results) => return results.remove(0).outcome,
        }
    }
}

/// [`run`], then commits what it left open.
async fn sql(session: &Lease, text: &str) -> Outcome {
    let outcome = run(session, text).await;
    if let Some(txn) = session.snapshot().txn {
        session.commit(txn.id).await.expect("commit");
    }
    outcome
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

/// What a draft still asks for, each line beside what the server has.
fn left(draft: &Draft) -> String {
    let lines: Vec<String> = draft
        .changed_lines()
        .into_iter()
        .map(|line| match line {
            DraftLine::Table => format!("table: {:?} / {:?}", draft.name(), draft.comment()),
            DraftLine::Column(id) => format!("wanted {:?}, was {:?}", draft.column(id), draft.column_was(id)),
            DraftLine::Key(id) => format!("wanted {:?}, was {:?}", draft.key(id), draft.key_was(id)),
        })
        .collect();
    format!("conflicts {:?}\n{}", draft.conflicts(), lines.join("\n"))
}

async fn open(engine: Engine) -> (Arc<Connection>, Lease) {
    let conn = step("open", Connection::open(profile(engine), ActivityLog::default())).await.expect("connect");
    let session = step("lease", conn.acquire(Borrower(1))).await.expect("a session");
    (conn, session)
}

#[test]
fn live_every_change_is_made_and_read_back() {
    each(engines(), every_change);
}

async fn every_change(engine: Engine) {
    let (conn, session) = open(engine).await;
    table(&session, engine, "jnana_alter_a").await;

    let mut d = Draft::of(read(&conn, engine, "jnana_alter_a").await);
    let (name, qty) = (line(&d, "name"), line(&d, "qty"));
    let (longer, short) = match engine {
        Engine::Oracle => ("VARCHAR2(40)", "VARCHAR2(10)"),
        Engine::MySql => ("varchar(40)", "varchar(10)"),
        // As typed: the server writes these back as "character varying".
        Engine::Postgres => ("varchar(40)", "varchar(10)"),
    };
    d.set_column_name(name, &n(engine, "title"));
    d.set_column_type(name, longer);
    d.set_column_comment(name, "What it is called");
    d.set_default(name, ColumnDefault::Expression("'none'".into()));
    d.drop_column(qty);
    let added = d.add_column();
    d.set_column_name(added, &n(engine, "note"));
    d.set_column_type(added, short);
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
    let after = d.onto(now).draft;
    assert!(after.is_unchanged(), "{engine:?}: {}", left(&after));
    // The session is free again and keeps no setting of the change.
    assert_eq!(session.state_pin(), None, "{engine:?}");
}

#[test]
fn live_a_failure_in_the_middle_is_told_as_it_is() {
    each(engines(), failure_in_the_middle);
}

async fn failure_in_the_middle(engine: Engine) {
    let (conn, session) = open(engine).await;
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
        let after = d.onto(now).draft;
        assert_eq!(after.changed_lines(), [DraftLine::Key(check)], "{engine:?}: {}", left(&after));
    }
    assert!(session.snapshot().txn.is_none(), "{engine:?}");
}

#[test]
fn live_a_created_table_is_not_created_again() {
    // PostgreSQL undoes the CREATE TABLE with the rest.
    each(engines().into_iter().filter(|e| *e != Engine::Postgres).collect(), created_once);
}

async fn created_once(engine: Engine) {
    let (conn, session) = open(engine).await;
    let drop = match engine {
        Engine::Oracle => "DROP TABLE jnana_alter_n PURGE",
        _ => "DROP TABLE IF EXISTS jnana_alter_n",
    };
    sql(&session, drop).await;
    let ticket = conn.new_table_schema(schema(engine), MetaRequest::now(None));
    let context = (*step("read", ticket).await.expect("the schema")).clone();
    let mut d = Draft::new_table(context);
    d.set_name("jnana_alter_n");
    let id = d.columns()[0].id;
    let v = d.add_column();
    d.set_column_name(v, "v");
    d.set_column_comment(v, "kept");
    // The second index is refused: more columns than a key takes on MariaDB
    // (error 1070; it makes a prefix of a value too long rather than
    // refusing), the same columns twice on Oracle (ORA-01408). Foreign keys
    // are part of CREATE TABLE, so they can't fail after it.
    let (first, second) = match engine {
        Engine::Oracle => {
            d.set_column_type(v, "VARCHAR2(100)");
            (vec![(v, false)], vec![(v, false)])
        }
        _ => {
            d.set_column_type(v, "int");
            let mut many = vec![(v, false)];
            for i in 0..32 {
                let extra = d.add_column();
                d.set_column_name(extra, &format!("c{i}"));
                d.set_column_type(extra, "int");
                many.push((extra, false));
            }
            (vec![(id, false)], many)
        }
    };
    let mut indexes = Vec::new();
    for (name, columns) in [("jnana_alter_n1", first), ("jnana_alter_n2", second)] {
        let index = d.add_key(NewKey::Index);
        d.set_key_name(index, name);
        d.set_key_columns(index, &columns);
        indexes.push(index);
    }

    let plan = d.plan().expect("a plan");
    let report = apply(&conn, &session, &d).await;
    assert!(matches!(report.outcome, ApplyOutcome::Failed { step: Some(2), .. }), "{engine:?}: {report:?}");
    let now = read(&conn, engine, "jnana_alter_n").await;
    let after = d.onto_after(now, &report.done_lines(&plan)).draft;
    assert!(!after.is_new_table());
    assert!(after.changed_lines().contains(&DraftLine::Key(indexes[1])), "{engine:?}: {}", left(&after));
    assert!(!after.changed_lines().contains(&DraftLine::Key(indexes[0])), "{engine:?}: {}", left(&after));
    let script = after.plan().expect("a plan").script();
    assert!(!script.contains("CREATE TABLE"), "{engine:?}: {script}");
    sql(&session, drop).await;
}

#[test]
fn live_a_lock_held_by_another_session_gives_up() {
    // Oracle doesn't obey its limit for every statement, and the wait is only
    // seen by a user who can read V$SESSION: not asserted here.
    each(engines().into_iter().filter(|e| *e != Engine::Oracle).collect(), lock_held);
}

async fn lock_held(engine: Engine) {
    let (conn, session) = open(engine).await;
    table(&session, engine, "jnana_alter_c").await;
    let mut d = Draft::of(read(&conn, engine, "jnana_alter_c").await);
    let added = d.add_column();
    d.set_column_name(added, "extra");
    d.set_column_type(added, "int");

    let other = step("lease", conn.acquire(Borrower(2))).await.expect("a second session");
    run(&other, "BEGIN").await;
    let wrote = run(&other, "UPDATE jnana_alter_c SET qty = 2 WHERE id = 1").await;
    assert!(!matches!(wrote, Outcome::Error(_)), "{wrote:?}");
    let txn = other.snapshot().txn.expect("left open").id;

    let report = apply(&conn, &session, &d).await;
    assert!(matches!(report.outcome, ApplyOutcome::Failed { lock_timeout: true, .. }), "{engine:?}: {report:?}");
    other.rollback(txn).await.expect("rollback");
    assert!(read(&conn, engine, "jnana_alter_c").await.column("extra").is_none(), "{engine:?}: nothing is lost");
    // Apply is there again.
    let report = apply(&conn, &session, &d).await;
    assert_eq!(report.outcome, ApplyOutcome::Applied, "{engine:?}: {report:?}");
}

/// The person's Stop while a change waits for its lock is told as cancelled,
/// not failed. (Oracle tells a stopped change as unknown.)
#[test]
fn live_a_stopped_change_is_told_as_stopped() {
    each(engines().into_iter().filter(|e| *e != Engine::Oracle).collect(), stopped_change);
}

async fn stopped_change(engine: Engine) {
    let (conn, session) = open(engine).await;
    table(&session, engine, "jnana_alter_s").await;
    let mut d = Draft::of(read(&conn, engine, "jnana_alter_s").await);
    let added = d.add_column();
    d.set_column_name(added, "extra");
    d.set_column_type(added, "int");

    let other = step("lease", conn.acquire(Borrower(2))).await.expect("a second session");
    run(&other, "BEGIN").await;
    // On MySQL the change then waits for the table's metadata lock, no row lock.
    run(&other, "UPDATE jnana_alter_s SET qty = 2 WHERE id = 1").await;
    let txn = other.snapshot().txn.expect("left open").id;

    let (tx, _events) = tokio::sync::mpsc::unbounded_channel();
    let (handle, done) = conn.apply_alter(&session, d.plan().expect("a plan"), RunRequest::default(), tx);
    // Long enough for the run to have seen that it waits.
    tokio::time::sleep(Duration::from_secs(5)).await;
    step("stop", handle.cancel()).await.expect("stopped");
    let report = step("apply", done).await.expect("the run ran");
    drop(handle);
    assert_eq!(report.outcome, ApplyOutcome::Stopped, "{engine:?}: {report:?}");
    other.rollback(txn).await.expect("rollback");
    assert!(read(&conn, engine, "jnana_alter_s").await.column("extra").is_none(), "{engine:?}");
}

/// MariaDB and MySQL, where the servers answer.
fn mysql() -> Vec<Engine> {
    only(Engine::MySql)
}

fn only(engine: Engine) -> Vec<Engine> {
    engines().into_iter().filter(|e| *e == engine).collect()
}

/// The single value of a one-row read.
async fn value(session: &Lease, text: &str) -> String {
    match sql(session, text).await {
        Outcome::Rows(rows) => rows.cell(0, 0).unwrap_or_default().to_string(),
        other => panic!("{text}: {other:?}"),
    }
}

async fn made(session: &Lease, drop: &str, statements: &[&str]) {
    sql(session, drop).await;
    for statement in statements {
        let outcome = sql(session, statement).await;
        assert!(!matches!(outcome, Outcome::Error(_)), "{statement}: {outcome:?}");
    }
}

#[test]
fn live_postgres_what_hangs_on_a_column_goes_in_sight() {
    each(only(Engine::Postgres), hangs_on_a_column);
}

async fn hangs_on_a_column(engine: Engine) {
    let (conn, session) = open(engine).await;
    made(
        &session,
        "DROP TABLE IF EXISTS jnana_alter_f",
        &[
            "CREATE TABLE jnana_alter_f (id integer PRIMARY KEY, a integer, note text, n serial)",
            "CREATE INDEX jnana_alter_f_part ON jnana_alter_f (a) WHERE note IS NOT NULL",
            "CREATE INDEX jnana_alter_f_expr ON jnana_alter_f (lower(note))",
            "CREATE STATISTICS jnana_alter_f_stats ON a, n FROM jnana_alter_f",
        ],
    )
    .await;
    let mut d = Draft::of(read(&conn, engine, "jnana_alter_f").await);
    let (note, serial) = (line(&d, "note"), line(&d, "n"));
    d.drop_column(note);
    d.drop_column(serial);
    let script = d.plan().expect("a plan");
    let shown = format!("{:?}", script.steps);
    for name in ["jnana_alter_f_part", "jnana_alter_f_expr", "jnana_alter_f_stats", "jnana_alter_f_n_seq"] {
        assert!(shown.contains(name), "{name} in {shown}");
    }
    let report = apply(&conn, &session, &d).await;
    assert_eq!(report.outcome, ApplyOutcome::Applied, "{report:?}");
    // Nothing of them is left that the plan didn't show.
    let left = value(&session, "SELECT COUNT(*) FROM pg_indexes WHERE tablename = 'jnana_alter_f'").await;
    assert_eq!(left, "1", "the primary key's");
}

#[test]
fn live_postgres_a_new_column_type_and_identity() {
    each(only(Engine::Postgres), identity_and_width);
}

/// What the plan claims about rewrites: the table's file changes.
async fn identity_and_width(engine: Engine) {
    let (conn, session) = open(engine).await;
    made(
        &session,
        "DROP TABLE IF EXISTS jnana_alter_g",
        &["CREATE TABLE jnana_alter_g (id integer, s smallint)", "INSERT INTO jnana_alter_g VALUES (1, 1)"],
    )
    .await;
    let file = "SELECT pg_relation_filenode('jnana_alter_g')::text";

    let before = value(&session, file).await;
    let mut d = Draft::of(read(&conn, engine, "jnana_alter_g").await);
    let s = line(&d, "s");
    d.set_column_type(s, "integer");
    assert_eq!(apply(&conn, &session, &d).await.outcome, ApplyOutcome::Applied);
    let widened = value(&session, file).await;
    assert_ne!(before, widened, "smallint to integer rewrites");

    // An identity on a column that was nullable: SET NOT NULL in the same statement.
    let mut d = Draft::of(read(&conn, engine, "jnana_alter_g").await);
    let id = line(&d, "id");
    d.set_default(id, ColumnDefault::Identity(jnana_db::Identity::ByDefault));
    let report = apply(&conn, &session, &d).await;
    assert_eq!(report.outcome, ApplyOutcome::Applied, "{report:?}");

    let mut d = Draft::of(read(&conn, engine, "jnana_alter_g").await);
    let added = d.add_column();
    d.set_column_name(added, "k");
    d.set_column_type(added, "bigint");
    d.set_default(added, ColumnDefault::Identity(jnana_db::Identity::ByDefault));
    let before = value(&session, file).await;
    assert_eq!(apply(&conn, &session, &d).await.outcome, ApplyOutcome::Applied);
    assert_ne!(before, value(&session, file).await, "a new identity column rewrites");
}

#[test]
fn live_postgres_a_type_it_cannot_convert_is_said_and_refused() {
    each(only(Engine::Postgres), wont_convert);
}

async fn wont_convert(engine: Engine) {
    let (conn, session) = open(engine).await;
    table(&session, engine, "jnana_alter_o").await;
    let mut d = Draft::of(read(&conn, engine, "jnana_alter_o").await);
    let name = line(&d, "name");
    d.set_column_type(name, "integer");
    let effects = d.plan().expect("a plan").steps.remove(0).effects;
    assert!(effects.iter().any(|e| matches!(e, jnana_db::Effect::WontConvert { .. })), "{effects:?}");
    let report = apply(&conn, &session, &d).await;
    assert!(matches!(&report.outcome, ApplyOutcome::Failed { message, .. } if message.contains("integer")), "{report:?}");
}

#[test]
fn live_oracle_identity_kind_and_number_digits() {
    each(only(Engine::Oracle), identity_kind_and_digits);
}

async fn identity_kind_and_digits(engine: Engine) {
    let (conn, session) = open(engine).await;
    made(
        &session,
        "DROP TABLE jnana_alter_h PURGE",
        &[
            "CREATE TABLE jnana_alter_h (id NUMBER(10) GENERATED BY DEFAULT AS IDENTITY, n NUMBER(10,2))",
            "INSERT INTO jnana_alter_h (n) VALUES (1.5)",
        ],
    )
    .await;
    let mut d = Draft::of(read(&conn, engine, "jnana_alter_h").await);
    let id = line(&d, "id");
    d.set_default(id, ColumnDefault::Identity(jnana_db::Identity::Always));
    let report = apply(&conn, &session, &d).await;
    assert_eq!(report.outcome, ApplyOutcome::Applied, "{report:?}");

    // Fewer digits before the point, the same precision: refused with values.
    let mut d = Draft::of(read(&conn, engine, "jnana_alter_h").await);
    let n = line(&d, "n");
    d.set_column_type(n, "NUMBER(10,4)");
    assert!(d.checks().iter().any(|c| matches!(c.what, jnana_db::CheckWhat::HasValues { .. })));
    let report = apply(&conn, &session, &d).await;
    assert!(matches!(&report.outcome, ApplyOutcome::Failed { message, .. } if message.contains("ORA-01440")), "{report:?}");
}

#[test]
fn live_a_slow_check_is_cut_and_reads_go_on() {
    each(engines(), slow_check);
}

async fn slow_check(engine: Engine) {
    let (conn, session) = open(engine).await;
    table(&session, engine, "jnana_alter_i").await;
    let sql = match engine {
        Engine::Postgres => "SELECT COUNT(*) FROM pg_sleep(10)",
        // SLEEP would answer instead of failing when cut.
        Engine::MySql => {
            "SELECT COUNT(*) FROM information_schema.columns a, information_schema.columns b, information_schema.columns c"
        }
        Engine::Oracle => "SELECT COUNT(*) FROM all_objects a, all_objects b, all_objects c",
    };
    let check = jnana_db::DraftCheck {
        line: DraftLine::Table,
        what: jnana_db::CheckWhat::Nulls { column: "x".into() },
        sql: sql.into(),
        filter: None,
    };
    let answer = step("the check", conn.draft_check(&check, MetaRequest::now(None))).await.expect("an answer");
    assert_eq!(*answer, jnana_db::CheckAnswer::TooSlow, "{engine:?}");
    read(&conn, engine, "jnana_alter_i").await;
}

#[test]
fn live_views_that_use_a_column_are_named() {
    each(engines(), views_named);
}

async fn views_named(engine: Engine) {
    let (conn, session) = open(engine).await;
    sql(&session, "DROP VIEW jnana_alter_jv").await;
    table(&session, engine, "jnana_alter_j").await;
    made(&session, "DROP VIEW jnana_alter_jv", &["CREATE VIEW jnana_alter_jv AS SELECT name FROM jnana_alter_j"]).await;
    let mut d = Draft::of(read(&conn, engine, "jnana_alter_j").await);
    let name = line(&d, "name");
    d.set_column_name(name, &n(engine, "title"));
    let check = d.checks().into_iter().find(|c| matches!(c.what, jnana_db::CheckWhat::ViewsUsing { .. })).expect("a check");
    let answer = step("the check", conn.draft_check(&check, MetaRequest::now(None))).await.expect("an answer");
    assert!(
        matches!(&*answer, jnana_db::CheckAnswer::Names(v) if v.iter().any(|v| v.to_lowercase().ends_with("jnana_alter_jv"))),
        "{engine:?}: {answer:?}"
    );
    sql(&session, "DROP VIEW jnana_alter_jv").await;
}

#[test]
fn live_mysql_quotes_defaults_and_places_survive() {
    each(mysql(), quotes_and_places);
}

/// Defaults and checks holding quotes, binary defaults, and `AFTER` naming a
/// column renamed or added by the same statement.
async fn quotes_and_places(engine: Engine) {
    let (conn, session) = open(engine).await;
    made(
        &session,
        "DROP TABLE IF EXISTS jnana_alter_k",
        &["CREATE TABLE jnana_alter_k (a int, b int, v varchar(20) DEFAULT (concat('it''s', 'x')), \
           w varbinary(4) DEFAULT 'ab', CHECK (v <> 'no''t'))"],
    )
    .await;
    let before = read(&conn, engine, "jnana_alter_k").await;
    let mut d = Draft::of(before.clone());
    let (a, b) = (line(&d, "a"), line(&d, "b"));
    d.set_column_name(b, "c");
    let added = d.add_column();
    d.set_column_name(added, "x");
    d.set_column_type(added, "int");
    d.move_column(added, 2);
    d.move_column(a, 2);
    for name in ["v", "w"] {
        let id = line(&d, name);
        d.set_column_comment(id, "kept");
    }
    let report = apply(&conn, &session, &d).await;
    assert_eq!(report.outcome, ApplyOutcome::Applied, "{report:?}");
    let after = read(&conn, engine, "jnana_alter_k").await;
    let names: Vec<&str> = after.columns.iter().map(|c| c.name.as_str()).collect();
    assert_eq!(names, ["c", "x", "a", "v", "w"]);
    for name in ["v", "w"] {
        assert_eq!(after.column(name).unwrap().default, before.column(name).unwrap().default, "{name}");
    }
}

#[test]
fn live_mysql_refuses_rather_than_changes_values() {
    each(mysql(), refuses_rather_than_changes);
}

async fn refuses_rather_than_changes(engine: Engine) {
    let (conn, session) = open(engine).await;
    table(&session, engine, "jnana_alter_e").await;
    sql(&session, "SET SESSION sql_mode = ''").await;
    sql(&session, "UPDATE jnana_alter_e SET name = NULL WHERE id = 1").await;
    let mut d = Draft::of(read(&conn, engine, "jnana_alter_e").await);
    let name = line(&d, "name");
    d.set_nullable(name, false);
    let report = apply(&conn, &session, &d).await;
    assert!(matches!(report.outcome, ApplyOutcome::Failed { step: Some(0), .. }), "{report:?}");
    assert!(read(&conn, engine, "jnana_alter_e").await.column("name").unwrap().nullable);
    // The session's own mode is put back.
    let mode = sql(&session, "SELECT @@SESSION.sql_mode").await;
    assert!(matches!(&mode, Outcome::Rows(r) if r.cell(0, 0) == Some("")), "{mode:?}");
}

/// The commonest types, each with a value at its edge: a wrong "fits" fails on
/// it.
fn sources(engine: Engine) -> &'static [(&'static str, &'static str)] {
    match engine {
        Engine::Postgres => &[
            ("integer", "-2147483648"),
            ("bigint", "9223372036854775807"),
            ("text", "repeat('x', 300)"),
            ("character varying(20)", "repeat('x', 20)"),
            ("boolean", "false"),
            ("numeric(10,2)", "99999999.99"),
            ("timestamp with time zone", "'2024-12-31 23:59:59.999999+00'"),
            ("timestamp without time zone", "'2024-12-31 23:59:59.999999'"),
            ("date", "'2024-12-31'"),
            ("uuid", "'00000000-0000-0000-0000-000000000000'"),
        ],
        Engine::MySql => &[
            ("int", "-2147483648"),
            ("bigint", "9223372036854775807"),
            ("varchar(20)", "repeat('x', 20)"),
            ("text", "repeat('x', 300)"),
            ("decimal(10,2)", "99999999.99"),
            ("datetime", "'2099-12-31 23:59:59'"),
            ("date", "'2099-12-31'"),
            ("tinyint(1)", "-128"),
            ("timestamp", "'2024-12-31 23:59:59'"),
            ("double", "1.5e300"),
        ],
        Engine::Oracle => &[
            ("NUMBER(10)", "9999999999"),
            ("NUMBER(19)", "9999999999999999999"),
            ("NUMBER(10,2)", "99999999.99"),
            ("NUMBER", "1.5"),
            ("VARCHAR2(20)", "RPAD('x', 20, 'x')"),
            ("VARCHAR2(200 CHAR)", "RPAD('x', 200, 'x')"),
            ("CHAR(1)", "'x'"),
            ("DATE", "SYSDATE"),
            ("TIMESTAMP(6)", "SYSTIMESTAMP"),
            ("CLOB", "'x'"),
            // Between the national and the database character sets, with
            // letters outside ASCII.
            ("VARCHAR2(40)", "'éàüß'"),
            ("NVARCHAR2(20)", "N'éàüß'"),
            ("NCHAR(4)", "N'éàüß'"),
        ],
    }
}

/// The offered types that can stand as a column's type.
fn offered(engine: Engine, version: &str) -> Vec<&'static str> {
    let needs_length = ["VARCHAR2", "NVARCHAR2", "RAW", "varchar", "varbinary"];
    jnana_db::Offer::of(engine, version)
        .types
        .iter()
        .filter_map(|t| t.usual.first().copied().or((!needs_length.contains(&t.name)).then_some(t.name)))
        .collect()
}

#[test]
fn live_every_fits_and_wont_convert_of_the_list_holds() {
    each(engines(), matrix);
}

async fn matrix(engine: Engine) {
    let (conn, session) = open(engine).await;
    let drop = match engine {
        Engine::Oracle => "DROP TABLE jnana_alter_m PURGE",
        _ => "DROP TABLE IF EXISTS jnana_alter_m",
    };
    let mut wrong = Vec::new();
    for &(from, value) in sources(engine) {
        let create = format!("CREATE TABLE jnana_alter_m (v {from})");
        let insert = format!("INSERT INTO jnana_alter_m (v) VALUES ({value})");
        let fresh = [create.as_str(), insert.as_str()];
        made(&session, drop, &fresh).await;
        let base = read(&conn, engine, "jnana_alter_m").await;
        let mut targets = offered(engine, &base.version);
        if engine == Engine::Oracle {
            targets.extend(["NVARCHAR2(2)", "NCHAR(2)", "NCHAR(10)", "VARCHAR2(2)", "VARCHAR2(40)"]);
        }
        for to in targets {
            let mut d = Draft::of(base.clone());
            let v = line(&d, "v");
            let fit = d.type_fit(v, to, &jnana_db::FitContext::default());
            // `None`: nothing is promised; what Oracle does with the national
            // types then is printed, to be read. The way back from them is a
            // `WontConvert`, asserted like the others.
            let is_national = |t: &str| t.starts_with("NV") || t.starts_with("NC");
            let national = engine == Engine::Oracle && (is_national(from) || is_national(to));
            let expected = match fit {
                jnana_db::TypeFit::Fits => Some(true),
                jnana_db::TypeFit::WontConvert(_) => Some(false),
                jnana_db::TypeFit::DependsOnValues(_) if national => None,
                _ => continue,
            };
            d.set_column_type(v, to);
            if d.is_unchanged() {
                continue;
            }
            let Some(alter) = d.plan().expect("a plan").steps.pop() else { continue };
            // PostgreSQL undoes it; elsewhere a change that was taken needs
            // the table again. MariaDB runs it as Apply would, in strict mode.
            if engine == Engine::Postgres {
                run(&session, "BEGIN").await;
            }
            if engine == Engine::MySql {
                sql(&session, "SET SESSION sql_mode = 'STRICT_ALL_TABLES'").await;
            }
            let outcome = run(&session, &alter.sql).await;
            let taken = !matches!(outcome, Outcome::Error(_));
            if engine == Engine::Postgres {
                run(&session, "ROLLBACK").await;
            } else if taken {
                made(&session, drop, &fresh).await;
            }
            match expected {
                Some(expected) if taken != expected => wrong.push(format!("{from} to {to}: {fit:?}, but {outcome:?}")),
                Some(_) => {}
                None => eprintln!("{from} to {to}: {fit:?}, {outcome:?}"),
            }
        }
    }
    sql(&session, drop).await;
    assert!(wrong.is_empty(), "{engine:?}:\n{}", wrong.join("\n"));
}

#[test]
fn live_a_new_not_null_column_on_rows() {
    each(engines(), new_not_null);
}

/// What the check says is what the server does: refused, or filled by MariaDB
/// even in the strict mode Apply runs under.
async fn new_not_null(engine: Engine) {
    let (conn, session) = open(engine).await;
    table(&session, engine, "jnana_alter_q").await;
    let mut d = Draft::of(read(&conn, engine, "jnana_alter_q").await);
    let added = d.add_column();
    d.set_column_name(added, &n(engine, "note"));
    d.set_column_type(added, if engine == Engine::Oracle { "VARCHAR2(10)" } else { "varchar(10)" });
    d.set_nullable(added, false);
    // MySQL under NO_ZERO_DATE (8's default) refuses a date it would have to
    // make up; MariaDB, and MySQL without that mode, fill a zero date in.
    let zero_date_refused = engine == Engine::MySql && {
        let version = value(&session, "SELECT VERSION()").await.to_ascii_lowercase();
        let mode = value(&session, "SELECT @@sql_mode").await;
        !version.contains("mariadb") && mode.split(',').any(|m| m == "NO_ZERO_DATE" || m == "TRADITIONAL")
    };
    if engine == Engine::MySql {
        // A date has no value of its own: does strict mode refuse it?
        let day = d.add_column();
        d.set_column_name(day, "day");
        d.set_column_type(day, "date");
        d.set_nullable(day, false);
    }
    let check = d.checks().into_iter().find(|c| matches!(c.what, jnana_db::CheckWhat::NewNotNull { .. })).expect("a check");
    let answer = step("the check", conn.draft_check(&check, MetaRequest::now(None))).await.expect("an answer");
    assert_eq!(*answer, jnana_db::CheckAnswer::Count(1), "{engine:?}");
    if zero_date_refused {
        // Said before it is sent.
        let day = jnana_db::CheckWhat::NewNotNull { column: "day".into(), refused: true };
        assert!(d.checks().iter().any(|c| c.what == day), "{:?}", d.checks());
    }
    let report = apply(&conn, &session, &d).await;
    if engine == Engine::MySql && !zero_date_refused {
        assert_eq!(report.outcome, ApplyOutcome::Applied, "{report:?}");
        assert_eq!(value(&session, "SELECT note FROM jnana_alter_q").await, "");
        assert_eq!(value(&session, "SELECT CAST(day AS CHAR) FROM jnana_alter_q").await, "0000-00-00");
    } else {
        assert!(matches!(report.outcome, ApplyOutcome::Failed { .. }), "{engine:?}: {report:?}");
    }
}

#[test]
fn live_mariadb_says_an_index_on_a_prefix() {
    each(mysql(), prefix_index);
}

async fn prefix_index(engine: Engine) {
    let (conn, session) = open(engine).await;
    // MariaDB alone shortens an index to a prefix; MySQL refuses it.
    let version = value(&session, "SELECT VERSION()").await;
    if !version.to_ascii_lowercase().contains("mariadb") {
        eprintln!("skipped: only MariaDB shortens an index to a prefix, and this server is MySQL {version}.");
        return;
    }
    made(
        &session,
        "DROP TABLE IF EXISTS jnana_alter_p",
        &["CREATE TABLE jnana_alter_p (id int PRIMARY KEY, v varchar(2000)) CHARACTER SET utf8mb4"],
    )
    .await;
    let mut d = Draft::of(read(&conn, engine, "jnana_alter_p").await);
    let v = line(&d, "v");
    let index = d.add_key(NewKey::Index);
    d.set_key_columns(index, &[(v, false)]);
    let plan = d.plan().expect("a plan");
    let said = jnana_db::Effect::IndexesPrefix { column: "v".into(), chars: 768 };
    assert!(plan.steps[0].effects.contains(&said), "{:?}", plan.steps[0].effects);
    let report = apply(&conn, &session, &d).await;
    assert_eq!(report.outcome, ApplyOutcome::Applied, "{report:?}");
    let rebased = d.onto_after(read(&conn, engine, "jnana_alter_p").await, &report.done_lines(&plan));
    assert!(rebased.draft.is_unchanged(), "{}", left(&rebased.draft));
    assert!(rebased.notes.iter().any(|n| matches!(n, jnana_db::RebaseNote::Differs { .. })), "{:?}", rebased.notes);
}

#[test]
fn live_mysql_modify_loses_nothing() {
    each(mysql(), modify_loses_nothing);
}

async fn modify_loses_nothing(engine: Engine) {
    let (conn, session) = open(engine).await;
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

/// The columns part of a table's details, read afresh.
async fn details(conn: &Connection, engine: Engine, name: &str, kind: ObjectKind) -> TableDetails {
    let request = MetaRequest { fresh: true, ..MetaRequest::now(None) };
    let ticket = conn.table_details_part(schema(engine), &n(engine, name), kind, DetailsPart::Columns, request);
    step("details", ticket).await.expect("the details").details.clone()
}

#[test]
fn live_table_details_bring_comments_defaults_and_expressions() {
    each(engines(), comments);
}

async fn comments(engine: Engine) {
    let (conn, session) = open(engine).await;
    let oracle = engine == Engine::Oracle;
    if oracle {
        sql(&session, "DROP MATERIALIZED VIEW jnana_comment_m").await;
        sql(&session, "DROP VIEW jnana_comment_v").await;
    } else {
        sql(&session, "DROP VIEW IF EXISTS jnana_comment_v").await;
    }
    table(&session, engine, "jnana_comment_t").await;
    let more: &[&str] = match engine {
        Engine::Postgres => &[
            "ALTER TABLE jnana_comment_t ADD total integer GENERATED ALWAYS AS (qty * 2) STORED",
            "ALTER TABLE jnana_comment_t ADD d varchar(10) DEFAULT 'none'",
            "ALTER TABLE jnana_comment_t ADD seq integer GENERATED ALWAYS AS IDENTITY",
            "COMMENT ON TABLE jnana_comment_t IS 'It''s a table'",
            "COMMENT ON COLUMN jnana_comment_t.name IS 'What it is called'",
        ],
        Engine::MySql => &[
            "ALTER TABLE jnana_comment_t ADD total int AS (qty * 2) VIRTUAL",
            "ALTER TABLE jnana_comment_t ADD d varchar(10) DEFAULT 'none'",
            "ALTER TABLE jnana_comment_t COMMENT = 'It''s a table'",
            "ALTER TABLE jnana_comment_t MODIFY name varchar(20) COMMENT 'What it is called'",
        ],
        Engine::Oracle => &[
            "ALTER TABLE jnana_comment_t ADD total NUMBER GENERATED ALWAYS AS (qty * 2) VIRTUAL",
            "ALTER TABLE jnana_comment_t ADD d VARCHAR2(10) DEFAULT 'none'",
            "ALTER TABLE jnana_comment_t ADD seq NUMBER GENERATED ALWAYS AS IDENTITY",
            "COMMENT ON TABLE jnana_comment_t IS 'It''s a table'",
            "COMMENT ON COLUMN jnana_comment_t.name IS 'What it is called'",
        ],
    };
    for statement in more {
        let outcome = sql(&session, statement).await;
        assert!(!matches!(outcome, Outcome::Error(_)), "{statement}: {outcome:?}");
    }

    let d = details(&conn, engine, "jnana_comment_t", ObjectKind::Table).await;
    assert_eq!(d.comment.as_deref(), Some("It's a table"), "{engine:?}");
    let column = |name: &str| d.columns.iter().find(|c| c.name == n(engine, name)).expect("the column");
    assert_eq!(column("name").comment.as_deref(), Some("What it is called"), "{engine:?}");
    assert_eq!(column("qty").comment, None, "{engine:?}: none is none, not empty");
    assert!(column("d").default.as_deref().is_some_and(|v| v.contains("none")), "{engine:?}: {:?}", column("d"));
    let total = column("total");
    assert!(total.generated, "{engine:?}: {total:?}");
    assert!(total.default.as_deref().is_some_and(|v| v.to_ascii_lowercase().contains("qty")), "{engine:?}: {total:?}");
    if engine != Engine::MySql {
        assert_eq!(column("seq").default.as_deref(), Some("GENERATED ALWAYS AS IDENTITY"), "{engine:?}");
    }

    let view = sql(&session, "CREATE VIEW jnana_comment_v AS SELECT id, name FROM jnana_comment_t").await;
    assert!(!matches!(view, Outcome::Error(_)), "{view:?}");
    let bare = details(&conn, engine, "jnana_comment_v", ObjectKind::View).await;
    assert_eq!(bare.comment, None, "{engine:?}: a view with none");
    // MySQL and MariaDB keep no comment for a view.
    if engine != Engine::MySql {
        let on = if oracle { "TABLE" } else { "VIEW" };
        sql(&session, &format!("COMMENT ON {on} jnana_comment_v IS 'A view'")).await;
        let seen = details(&conn, engine, "jnana_comment_v", ObjectKind::View).await;
        assert_eq!(seen.comment.as_deref(), Some("A view"), "{engine:?}");
    }
    // A materialized view's comment is kept elsewhere. Making one takes a
    // privilege the user may lack.
    if oracle {
        let made = sql(&session, "CREATE MATERIALIZED VIEW jnana_comment_m AS SELECT id, name FROM jnana_comment_t").await;
        if matches!(made, Outcome::Error(_)) {
            eprintln!("skipped, materialized view: {made:?}");
        } else {
            sql(&session, "COMMENT ON MATERIALIZED VIEW jnana_comment_m IS 'Kept'").await;
            let kept = details(&conn, engine, "jnana_comment_m", ObjectKind::MaterializedView).await;
            assert_eq!(kept.comment.as_deref(), Some("Kept"));
            sql(&session, "DROP MATERIALIZED VIEW jnana_comment_m").await;
        }
    }
    sql(&session, "DROP VIEW jnana_comment_v").await;
    sql(&session, if oracle { "DROP TABLE jnana_comment_t PURGE" } else { "DROP TABLE jnana_comment_t" }).await;
}
