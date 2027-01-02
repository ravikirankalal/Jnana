//! Integration tests against the local development servers (see CLAUDE.md).
//! Run with `JNANA_LIVE_TESTS=1 cargo test -p jnana-db --test live`.

#![recursion_limit = "256"]

use std::sync::Arc;
use std::time::{Duration, Instant};

use jnana_db::{
    ActivityLog, ColumnInfo, Connection, ConnectionEvent, ConnectionEvents, ConnectionProfile, DatabaseInfo, DbObject, DetailsPart, Engine,
    Epoch, ErrorKind, FIRST_CHUNK_ROWS, Gated, InFlight, Link, MetaRequest, ObjectKind, Origin, Outcome, Plan, Reason,
    ReconnectMode, RefuseReason, ResultSet, RollbackCause, RunRequest, SchemaInfo, SchemaSnapshot, SessionEvent,
    SessionEvents, SessionId, StatementResult, StreamEvent, StreamOutcome, TableDetails, TxnError, TxnId, TxnOrigin,
    UserSession, ValueKind,
};
use jnana_db::{Borrower, Lease, Party, Pin, PooledConn, Share};

/// The connection's first session, where these tests run (the session API
/// in the shape the older tests use).
trait S1 {
    fn s1(&self) -> Arc<UserSession>;
    fn conn(&self) -> &Connection;

    async fn run_script(&self, sql: &str, limit: usize, req: RunRequest) -> Gated<Vec<StatementResult>> {
        let (handle, done) = self.s1().start_script(sql, limit, req);
        let r = done.await.expect("the run ran");
        drop(handle);
        r
    }

    async fn run_streaming(&self, sql: &str, limit: usize, req: RunRequest, tx: tokio::sync::mpsc::Sender<StreamEvent>) -> Gated<()> {
        let (handle, done) = self.s1().start_streaming(sql, limit, req, tx);
        let r = done.await.expect("the run ran");
        drop(handle);
        r
    }

    async fn run_statement_at(
        &self,
        src: &str,
        cursor: usize,
        limit: usize,
        req: RunRequest,
    ) -> Gated<Option<(std::ops::Range<usize>, StatementResult)>> {
        let (handle, done) = self.s1().start_statement_at(src, cursor, limit, req);
        let r = done.await.expect("the run ran");
        drop(handle);
        r
    }

    async fn explain(&self, sql: &str, analyze: bool, req: RunRequest) -> anyhow::Result<Gated<Plan>> {
        let (handle, done) = self.s1().start_explain(sql, analyze, req);
        let r = done.await.expect("the run ran");
        drop(handle);
        r
    }

    async fn check_alive(&self) -> bool {
        self.s1().check_alive().await
    }

    async fn commit(&self, txn: TxnId) -> Result<(), TxnError> {
        self.s1().commit(txn).await
    }

    async fn rollback(&self, txn: TxnId) -> Result<(), TxnError> {
        self.s1().rollback(txn).await
    }

    /// Plans `changes` as the grid does (catalog types matched to its columns
    /// by name), runs the plan in an edit transaction and commits it. A
    /// failed step has rolled it all back.
    async fn apply_edits(
        &self,
        target: &jnana_db::sql::TableRef,
        columns: &[jnana_db::Column],
        keys: &[usize],
        changes: &[jnana_db::sql::RowChange],
    ) -> anyhow::Result<jnana_db::AppliedEdits> {
        let plan = self.edit_plan(target, columns, keys, changes).await?;
        let user = self.s1();
        let txn = user.begin_edits(None).await?;
        let applied = user.run_edits(txn, &plan, None, None).await?;
        user.commit_edits(txn, None).await?;
        Ok(applied)
    }

    async fn edit_plan(
        &self,
        target: &jnana_db::sql::TableRef,
        columns: &[jnana_db::Column],
        keys: &[usize],
        changes: &[jnana_db::sql::RowChange],
    ) -> anyhow::Result<jnana_db::sql::EditPlan> {
        let catalog = self
            .conn()
            .list_columns(&target.schema, &target.name, jnana_db::MetaRequest::default())
            .await
            .map_err(|e| anyhow::anyhow!("{e}"))?;
        let edit_columns: Vec<jnana_db::sql::EditColumn> = columns
            .iter()
            .map(|c| {
                let bind_type = catalog.iter().find(|k| k.name == c.name).and_then(|k| k.bind_type.clone());
                jnana_db::sql::EditColumn::new(c.name.clone(), c.type_name.clone(), bind_type)
            })
            .collect();
        Ok(jnana_db::sql::edit_plan(self.conn().engine(), target, &edit_columns, keys, changes)?)
    }

    async fn set_current_schema(&self, schema: &str) -> anyhow::Result<()> {
        self.s1().set_current_schema(schema).await
    }

    fn schema_switch_sql(&self, schema: &str) -> String {
        self.s1().schema_switch_sql(schema)
    }

    fn search_path(&self) -> Option<String> {
        self.s1().search_path()
    }

    async fn reconnect(&self) -> anyhow::Result<()> {
        self.s1().reconnect_staged(|_, _| {}).await.map_err(|e| anyhow::anyhow!(e))
    }

    fn s1_events(&self) -> SessionEvents {
        self.s1().events()
    }

    // S1's state, read from the session (the `Connection` wrappers went in step 7).
    fn snapshot(&self) -> jnana_db::SessionSnapshot {
        self.s1().snapshot()
    }

    fn in_transaction(&self) -> bool {
        self.snapshot().txn.is_some()
    }

    fn is_alive(&self) -> bool {
        self.snapshot().link == jnana_db::Link::Connected
    }

    fn status(&self) -> jnana_db::Link {
        self.snapshot().link
    }

    fn latency(&self) -> Option<Duration> {
        self.snapshot().latency
    }

    fn auto_rollback_in(&self) -> Option<Duration> {
        self.s1().auto_rollback_in()
    }

    fn server_info(&self) -> jnana_db::ServerInfo {
        self.s1().server_info()
    }

    fn current_schema(&self) -> Option<String> {
        self.s1().current_schema()
    }
}

impl S1 for Connection {
    fn s1(&self) -> Arc<UserSession> {
        self.session(SessionId::FIRST).expect("S1 is open")
    }

    fn conn(&self) -> &Connection {
        self
    }
}

/// Metadata reads through the scheduler, awaited.
async fn objects(conn: &Connection) -> anyhow::Result<Vec<DbObject>> {
    Ok((*conn.list_objects(MetaRequest::soon()).await?).clone())
}

async fn columns(conn: &Connection, schema: &str, table: &str) -> anyhow::Result<Vec<ColumnInfo>> {
    Ok((*conn.list_columns(schema, table, MetaRequest::soon()).await?).clone())
}

async fn load_schema(conn: &Connection) -> anyhow::Result<SchemaSnapshot> {
    objects(conn).await.map(SchemaSnapshot::new)
}

async fn databases(conn: &Connection) -> anyhow::Result<Vec<DatabaseInfo>> {
    Ok((*conn.list_databases(MetaRequest::now(None)).await?).clone())
}

async fn schemas(conn: &Connection, db: &str) -> anyhow::Result<Vec<SchemaInfo>> {
    Ok((*conn.list_schemas(db, MetaRequest::now(None)).await?).clone())
}

/// Every part of a table's details (one read on PostgreSQL / MySQL).
async fn details(conn: &Connection, schema: &str, name: &str, kind: ObjectKind) -> anyhow::Result<TableDetails> {
    let mut out: Option<TableDetails> = None;
    for part in DetailsPart::ALL {
        let p = conn.table_details_part(schema, name, kind, part, MetaRequest::now(None)).await?;
        let d = p.details.clone();
        let o = out.get_or_insert_with(|| d.clone());
        for got in &p.parts {
            match got {
                DetailsPart::Columns => (o.columns, o.row_estimate) = (d.columns.clone(), d.row_estimate),
                DetailsPart::Indexes => (o.indexes, o.size_bytes) = (d.indexes.clone(), d.size_bytes),
                DetailsPart::Constraints => o.constraints = d.constraints.clone(),
                DetailsPart::Ddl => o.ddl = d.ddl.clone(),
            }
        }
        if p.parts.len() == DetailsPart::ALL.len() {
            break;
        }
    }
    Ok(out.expect("details"))
}

fn enabled() -> bool {
    let on = std::env::var("JNANA_LIVE_TESTS").is_ok_and(|v| v == "1");
    if !on {
        eprintln!("skipped: set JNANA_LIVE_TESTS=1 to run live database tests");
    }
    on
}

fn profile(engine: Engine) -> ConnectionProfile {
    let mut p = ConnectionProfile::new(engine);
    p.name = format!("live {}", engine.label());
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
            // `host:port` to reach it another way than the local forward
            // (the server itself, a tunnel's end), for the break's tests.
            if let Ok(addr) = std::env::var("JNANA_ORACLE_ADDR")
                && let Some((host, port)) = addr.rsplit_once(':')
                && let Ok(port) = port.parse()
            {
                (p.host, p.port) = (host.into(), port);
            }
        }
    }
    p.password = "jnana".into();
    p
}

fn block_on<F: std::future::Future>(f: F) -> F::Output {
    jnana_db::runtime().block_on(f)
}

/// Every step gets a deadline, so a wedged session fails the test instead of
/// hanging it.
const STEP: Duration = Duration::from_secs(30);

async fn step<T>(what: &str, f: impl std::future::Future<Output = T>) -> T {
    tokio::time::timeout(STEP, f).await.unwrap_or_else(|_| panic!("{what}: no answer within {STEP:?}"))
}

/// Runs `sql` as typed, answering the gate's questions with yes (resubmits
/// once with the token). Panics on a refusal.
async fn script(conn: &Connection, sql: &str, limit: usize) -> Vec<StatementResult> {
    match step(sql, conn.run_script(sql, limit, RunRequest::you())).await {
        Gated::Ran(r) => r,
        Gated::NeedsConfirmation(c) => match step(sql, conn.run_script(sql, limit, RunRequest::with_token(Some(c.token)))).await {
            Gated::Ran(r) => r,
            other => panic!("{sql}: confirmed, but {other:?}"),
        },
        Gated::Refused(r) => panic!("{sql}: refused: {r}"),
    }
}

/// The gate's answer to typed `sql`, with nothing sent unless it ran.
async fn gated(conn: &Connection, sql: &str) -> Gated<Vec<StatementResult>> {
    step(sql, conn.run_script(sql, 10, RunRequest::you())).await
}

fn refusal(g: Gated<Vec<StatementResult>>) -> RefuseReason {
    match g {
        Gated::Refused(r) => r.reason,
        other => panic!("expected a refusal, got {other:?}"),
    }
}

/// [`Connection::explain`] answering the gate's questions with yes.
async fn explain(conn: &Connection, sql: &str, analyze: bool) -> anyhow::Result<jnana_db::Plan> {
    match step(sql, conn.explain(sql, analyze, RunRequest::you())).await? {
        Gated::Ran(p) => Ok(p),
        Gated::NeedsConfirmation(c) => match step(sql, conn.explain(sql, analyze, RunRequest::with_token(Some(c.token)))).await? {
            Gated::Ran(p) => Ok(p),
            other => panic!("{sql}: confirmed, but {other:?}"),
        },
        Gated::Refused(r) => Err(r.into()),
    }
}

async fn one(conn: &Connection, sql: &str, limit: usize) -> StatementResult {
    let mut r = script(conn, sql, limit).await;
    assert_eq!(r.len(), 1, "{sql}: {r:?}");
    r.pop().unwrap()
}

/// Waits for the S1 that replaces a lost one. The pool closes a lost
/// connection nobody borrows and opens another, so for a moment there is no
/// S1: the app's runs wait in `acquire` meanwhile, and these tests, which run
/// on S1 itself, wait for its events. `events` must be from before the loss.
async fn s1_replaced(events: &mut ConnectionEvents) {
    step("a new S1", async {
        let mut closed = false;
        while let Some(event) = events.recv().await {
            match event {
                ConnectionEvent::SessionClosed { session: SessionId::FIRST } => closed = true,
                ConnectionEvent::SessionOpened { session: SessionId::FIRST, .. } if closed => return,
                _ => {}
            }
        }
        panic!("the connection closed before S1 was replaced");
    })
    .await;
}

/// Every write waits for COMMIT: commits what is open, if anything.
async fn commit_open(conn: &Connection) {
    if let Some(t) = conn.snapshot().txn {
        step("commit", conn.commit(t.id)).await.expect("commit");
    }
}

/// [`one`] and COMMIT: setup and teardown that others must see.
async fn apply(conn: &Connection, sql: &str) -> StatementResult {
    let r = one(conn, sql, 10).await;
    commit_open(conn).await;
    r
}

fn rows(r: &StatementResult) -> &ResultSet {
    match &r.outcome {
        Outcome::Rows(rs) => rs,
        other => panic!("{}: expected rows, got {other:?}", r.sql),
    }
}

fn affected(r: &StatementResult) -> u64 {
    match &r.outcome {
        Outcome::Affected(n) => *n,
        other => panic!("{}: expected affected count, got {other:?}", r.sql),
    }
}

/// The open transaction's id.
fn open_txn(conn: &Connection) -> TxnId {
    conn.snapshot().txn.expect("a transaction is open").id
}

/// The events already published.
fn drain(events: &mut SessionEvents) -> Vec<SessionEvent> {
    std::iter::from_fn(|| events.try_recv()).collect()
}

/// The events other than `State`.
fn typed(events: &[SessionEvent]) -> Vec<SessionEvent> {
    events.iter().filter(|e| !matches!(e, SessionEvent::State(_))).cloned().collect()
}

/// The `State` events.
fn states(events: &[SessionEvent]) -> Vec<jnana_db::SessionSnapshot> {
    events.iter().filter_map(|e| if let SessionEvent::State(s) = e { Some(s.clone()) } else { None }).collect()
}

/// Receives events until one matches `pred`; returns all of them.
async fn wait_for(events: &mut SessionEvents, what: &str, pred: impl Fn(&SessionEvent) -> bool) -> Vec<SessionEvent> {
    let mut seen = Vec::new();
    step(what, async {
        while let Some(e) = events.recv().await {
            let done = pred(&e);
            seen.push(e);
            if done {
                return;
            }
        }
        panic!("{what}: the stream ended: {seen:?}");
    })
    .await;
    seen
}

fn error(r: &StatementResult) -> &str {
    match &r.outcome {
        Outcome::Error(e) => e,
        other => panic!("{}: expected an error, got {other:?}", r.sql),
    }
}

struct Case {
    engine: Engine,
    typed_select: &'static str,
    expected_kinds: &'static [ValueKind],
    zero_rows: &'static str,
    missing_table: &'static str,
    error_code: &'static str,
    big_select: &'static str,
    sleep: &'static str,
    ping: &'static str,
    schema: &'static str,
    table: &'static str,
}

async fn exercise(case: Case) -> Arc<Connection> {
    let log = ActivityLog::default();
    let conn = step("connect", Connection::open(profile(case.engine), log.clone())).await.expect("connect");

    // ServerInfo
    let info = &conn.info;
    assert!(!info.version.is_empty(), "{info:?}");
    assert!(!info.current_user.is_empty(), "{info:?}");
    assert!(!info.session_id.is_empty(), "{info:?}");
    eprintln!("{}: {info:?}", case.engine.label());

    // SELECT with rows and typed columns
    let r = one(&conn, case.typed_select, 100).await;
    let rs = rows(&r);
    assert_eq!(rs.row_count(), 3);
    assert!(!rs.truncated);
    let kinds: Vec<ValueKind> = rs.columns.iter().map(|c| c.kind).collect();
    assert_eq!(kinds, case.expected_kinds, "{:?}", rs.columns);
    assert!(rs.cell(0, 0).is_some());

    // Zero-row SELECT keeps its columns
    let r = one(&conn, case.zero_rows, 100).await;
    let rs = rows(&r);
    assert_eq!(rs.row_count(), 0);
    let names: Vec<String> = rs.columns.iter().map(|c| c.name.to_ascii_lowercase()).collect();
    assert_eq!(names, ["id", "email"], "{:?}", rs.columns);

    // Error includes the server's code; the script stops at the error.
    let sql = format!("{};\n{}", case.missing_table, case.ping);
    let results = script(&conn, &sql, 100).await;
    assert_eq!(results.len(), 1, "script must stop at the first error");
    let msg = error(&results[0]);
    assert!(msg.contains(case.error_code), "{msg}");

    // Row-limit truncation, and the session stays usable.
    let started = Instant::now();
    let r = one(&conn, case.big_select, 100).await;
    let rs = rows(&r);
    assert_eq!(rs.row_count(), 100);
    assert!(rs.truncated);
    eprintln!("{}: truncated fetch took {:?}", case.engine.label(), started.elapsed());
    let r = one(&conn, case.ping, 100).await;
    assert_eq!(rows(&r).row_count(), 1);

    // Cancel a long statement through its handle (the control lane).
    let started = Instant::now();
    let (handle, done) = conn.s1().start_script(case.sleep, 100, RunRequest::you());
    tokio::time::sleep(Duration::from_millis(1500)).await;
    let cancelled = step("cancel", handle.cancel()).await;
    let results = tokio::time::timeout(Duration::from_secs(20), done)
        .await
        .expect("query hung after cancel")
        .expect("the run ran")
        .ran()
        .expect("ran");
    drop(handle);
    match cancelled {
        Ok(()) => {
            assert!(matches!(results[0].outcome, Outcome::Error(_)), "cancelled query must fail: {results:?}");
            assert!(started.elapsed() < Duration::from_secs(8), "cancel took {:?}", started.elapsed());
            eprintln!("{}: cancelled: {}", case.engine.label(), error(&results[0]));
        }
        Err(e) => {
            // Allowed only for Oracle (needs ALTER SYSTEM); it must report, not hang.
            assert_eq!(case.engine, Engine::Oracle, "cancel failed: {e:#}");
            eprintln!("{}: cancel reported: {e:#}", case.engine.label());
            // The block then ran to its end. Jnana can't see inside PL/SQL, so
            // a block that succeeded may have written: it holds an implicit
            // transaction until it is ended (batch B). Nothing changed here.
            if !matches!(results[0].outcome, Outcome::Error(_))
                && let Some(t) = conn.snapshot().txn
            {
                assert_eq!(t.opened_by, TxnOrigin::Implicit);
                step("roll back the block", conn.rollback(t.id)).await.expect("rollback");
            }
        }
    }
    // Usable after the cancel attempt, whatever its result.
    let r = one(&conn, case.ping, 100).await;
    assert_eq!(rows(&r).row_count(), 1, "usable after cancel");
    assert!(step("check_alive", conn.check_alive()).await);

    // Streaming: first chunk right away, then bigger chunks, limit respected.
    let (tx, mut rx) = tokio::sync::mpsc::channel(16);
    let runner = conn.clone();
    let streamed = format!("{};\n{}", case.big_select, case.zero_rows);
    let task = jnana_db::spawn(async move { runner.run_streaming(&streamed, 5_000, RunRequest::you(), tx).await });
    let mut chunks: Vec<usize> = Vec::new();
    let mut ncols = Vec::new();
    let mut done = Vec::new();
    while let Some(ev) = step("stream event", rx.recv()).await {
        match ev {
            StreamEvent::Started { .. } => {}
            StreamEvent::Columns { columns, stmt } => ncols.push((stmt, columns.len())),
            StreamEvent::Rows { cells, stmt } => {
                assert_eq!(stmt, 0);
                let n = ncols[0].1;
                assert_eq!(cells.len() % n, 0);
                chunks.push(cells.len() / n);
            }
            StreamEvent::Done { summary, .. } => done.push(summary),
        }
    }
    step("stream end", task).await.unwrap();
    assert_eq!(done.len(), 2, "{done:?}");
    assert_eq!(done[0].outcome, StreamOutcome::Rows { count: 5_000, truncated: true });
    assert_eq!(done[1].outcome, StreamOutcome::Rows { count: 0, truncated: false });
    assert_eq!(ncols.iter().map(|c| c.0).collect::<Vec<_>>(), [0, 1]);
    assert_eq!(chunks.iter().sum::<usize>(), 5_000);
    assert!(chunks[0] <= FIRST_CHUNK_ROWS && chunks.len() >= 3, "{chunks:?}");
    eprintln!(
        "{}: streamed {chunks:?}, first rows after {:?}, total {:?}",
        case.engine.label(),
        done[0].first_rows_after,
        done[0].elapsed
    );
    let r = one(&conn, case.ping, 100).await;
    assert_eq!(rows(&r).row_count(), 1, "usable after streaming");
    assert!(conn.is_alive());

    // Schema browsing
    let objects = step("list_objects", objects(&conn)).await.expect("list_objects");
    let obj = objects
        .iter()
        .find(|o| o.schema.eq_ignore_ascii_case(case.schema) && o.name.eq_ignore_ascii_case(case.table))
        .unwrap_or_else(|| panic!("{}.{} not in {objects:?}", case.schema, case.table));
    assert_eq!(obj.kind, ObjectKind::Table);
    let cols = step("list_columns", columns(&conn, &obj.schema, &obj.name)).await.expect("list_columns");
    let id = cols.iter().find(|c| c.name.eq_ignore_ascii_case("id")).unwrap_or_else(|| panic!("no id column in {cols:?}"));
    assert!(id.primary_key && !id.nullable, "{id:?}");
    assert!(cols.iter().any(|c| c.name.eq_ignore_ascii_case("email")));

    // Inspector details.
    let details = step("table_details", details(&conn, &obj.schema, &obj.name, obj.kind)).await.expect("table_details");
    eprintln!("{}: {} columns, indexes {:?}", case.engine.label(), details.columns.len(), details.indexes);
    assert!(details.columns.iter().any(|c| c.name.eq_ignore_ascii_case("id") && c.primary_key), "{details:?}");
    assert!(details.indexes.iter().any(|i| i.primary && i.unique), "{:?}", details.indexes);
    let ddl = details.ddl.as_ref().expect("ddl");
    assert!(ddl.to_ascii_uppercase().contains("CREATE TABLE"), "{ddl}");
    assert!(ddl.to_ascii_uppercase().contains(&case.table.to_ascii_uppercase()), "{ddl}");

    // Session schema: read at connect, switched with the engine's statement.
    let current = conn.current_schema().expect("current schema after connect");
    assert!(current.eq_ignore_ascii_case(case.schema), "{current}");
    let switch = conn.schema_switch_sql(&current);
    step("set_current_schema", conn.set_current_schema(&current)).await.expect("switch schema");
    assert_eq!(conn.current_schema().as_deref(), Some(current.as_str()));
    assert!(log.since(0).iter().any(|e| e.origin == Origin::Internal && e.sql == switch && e.status.is_ok()), "{switch}");

    let snapshot = step("load_schema", load_schema(&conn)).await.expect("load_schema");
    assert!(snapshot.find(case.schema, case.table).is_some());
    if case.engine == Engine::Oracle {
        // A second object of the same owner (row-header bit vector, patch 7).
        let view = snapshot.find("JNANA", "CUSTOMERS_BY_COUNTRY").unwrap_or_else(|| panic!("view missing: {objects:?}"));
        assert_eq!(view.kind, ObjectKind::View);
    }

    // The preview query runs.
    let r = one(&conn, &conn.preview_sql(obj, 5), 100).await;
    assert_eq!(rows(&r).row_count(), 5);

    if case.engine == Engine::Oracle {
        // Oracle has no LIMIT: a query tab's statement, and each statement
        // of a script, is sent with FETCH FIRST / OFFSET (decision 13); the
        // result keeps the typed text and says what ran.
        let typed = "SELECT id FROM customers ORDER BY id LIMIT 2";
        let Gated::Ran(Some((_, r))) = step("LIMIT at the cursor", conn.run_statement_at(typed, 0, 100, RunRequest::you())).await
        else {
            panic!("{typed}: not run")
        };
        assert_eq!(r.sql, typed);
        assert_eq!(rows(&r).row_count(), 2);
        assert_eq!(r.note.as_deref(), Some("Ran as: … FETCH FIRST 2 ROWS ONLY (Oracle has no LIMIT)"));
        let rs = script(&conn, "SELECT id FROM customers ORDER BY id LIMIT 1;\nSELECT id FROM customers ORDER BY id LIMIT 1 OFFSET 1", 100).await;
        assert_eq!(rs.len(), 2);
        assert!(rs.iter().all(|r| rows(r).row_count() == 1 && r.note.as_deref().is_some_and(|n| n.starts_with("Ran as: …"))), "{rs:?}");
        assert_ne!(rows(&rs[0]).cell(0, 0), rows(&rs[1]).cell(0, 0), "OFFSET 1 skips the first row");
        // Activity shows what was sent.
        assert!(log.since(0).iter().any(|e| e.origin == Origin::User && e.sql.contains("FETCH FIRST 2 ROWS ONLY")));
    }

    // Query plans.
    let plan = explain(&conn, case.typed_select, false).await.expect("explain");
    eprintln!("{}: plan root {:?} ({} nodes)", case.engine.label(), plan.root.op, plan.root.iter().len());
    assert!(!plan.raw.is_empty() && !plan.root.op.is_empty() && !plan.analyzed);
    assert!(plan.root.iter().iter().any(|n| n.est_rows.is_some()), "{plan:#?}");
    let analyzed = explain(&conn, case.typed_select, true).await;
    if case.engine == Engine::Oracle {
        let e = analyzed.expect_err("Oracle analyze must be refused").to_string();
        assert!(e.contains("not available for Oracle"), "{e}");
    } else {
        let plan = analyzed.expect("explain analyze");
        assert!(plan.analyzed);
        assert!(plan.root.iter().iter().any(|n| n.actual_rows.is_some()), "{plan:#?}");
    }
    if case.engine != Engine::Oracle {
        // Measuring a DML runs it: in Jnana's transaction, which waits.
        match explain(&conn, "DELETE FROM customers WHERE 1 = 0", true).await {
            Ok(plan) => assert!(plan.analyzed),
            // MySQL 8 analyzes only what its iterator runs: not a write.
            // MariaDB (the same engine here) measures it.
            Err(e) => assert!(case.engine == Engine::MySql && e.to_string().contains("can’t Explain Analyze"), "analyze DML: {e}"),
        }
        if let Some(t) = conn.snapshot().txn {
            step("rollback", conn.rollback(t.id)).await.expect("rollback");
        }
    }
    assert!(step("explain two", conn.explain("SELECT 1; SELECT 2", false, RunRequest::you())).await.is_err());

    // Activity log has both origins.
    let entries = log.since(0);
    assert!(entries.iter().any(|e| e.origin == Origin::User && e.status.is_ok()));
    assert!(entries.iter().any(|e| e.origin == Origin::User && e.status.is_err()));
    assert!(entries.iter().any(|e| e.origin == Origin::Internal && e.sql.starts_with("-- connect")));
    // Explain runs the user's statement and is logged as theirs (batch A:
    // "every path goes through the gate, including Explain"); Oracle's
    // EXPLAIN PLAN is Jnana's own statement on the metadata lane.
    let explain_origin = if case.engine == Engine::Oracle { Origin::Internal } else { Origin::User };
    assert!(
        entries.iter().any(|e| e.origin == explain_origin && e.sql.to_ascii_uppercase().contains("EXPLAIN")),
        "{}: an EXPLAIN logged as {explain_origin:?}",
        case.engine.label()
    );
    assert!(entries.iter().any(|e| e.origin == Origin::Internal && e.status.is_ok() && !e.sql.starts_with("--")));
    conn
}

#[test]
fn live_postgres() {
    if !enabled() {
        return;
    }
    block_on(async {
        let conn = exercise(Case {
            engine: Engine::Postgres,
            typed_select: "SELECT id, email, is_active, created_at, metadata FROM customers ORDER BY id LIMIT 3",
            expected_kinds: &[ValueKind::Number, ValueKind::Text, ValueKind::Bool, ValueKind::Temporal, ValueKind::Json],
            zero_rows: "SELECT id, email FROM customers WHERE false",
            missing_table: "SELECT * FROM no_such_table",
            error_code: "42P01",
            big_select: "SELECT * FROM orders",
            sleep: "SELECT pg_sleep(30)",
            ping: "SELECT 1",
            schema: "public",
            table: "customers",
        })
        .await;

        // History hook records user statements.
        let dir = std::env::temp_dir().join(format!("jnana-live-history-{}", std::process::id()));
        let history = jnana_db::Store::at(&dir).open_history().expect("history");
        conn.set_history(Some(history.clone()));
        one(&conn, "SELECT 42", 10).await;
        one(&conn, "SELECT * FROM no_such_table", 10).await;
        // Written in the background.
        history.flush();
        let recent = history.recent(Some(conn.profile.id), 10);
        assert_eq!(recent.len(), 2, "{recent:?}");
        assert!(!recent[0].ok && recent[0].summary.contains("42P01"));
        assert!(recent[1].ok && recent[1].sql == "SELECT 42");
        // The read's run, with its outcome (never its rows, phase 23).
        let key = jnana_db::QueryKey::of(conn.profile.id, Engine::Postgres, "select 42;");
        let page = history.runs(key, &jnana_db::RunFilter::default(), None, 10).expect("runs");
        assert_eq!(page.runs.len(), 1);
        assert_eq!((page.runs[0].rows, page.runs[0].command.as_deref()), (Some(1), Some("SELECT 1")));
        assert_eq!(history.result_usage().expect("usage"), (0, 0), "no result kept");
        conn.set_history(None);
        std::fs::remove_dir_all(&dir).ok();

        let r = one(&conn, "SELECT is_active FROM customers ORDER BY id LIMIT 1", 10).await;
        assert!(matches!(rows(&r).cell(0, 0), Some("true" | "false")));

        // A foreign key, and the composed DDL.
        let orders = step("orders details", details(&conn, "public", "orders", ObjectKind::Table)).await.expect("orders");
        assert!(orders.is_foreign_key("customer_id"), "{:?}", orders.constraints);
        assert_eq!(orders.references(), ["customers(id)"]);
        let fk = orders.listed_constraints().find(|c| c.kind == jnana_db::ConstraintKind::ForeignKey).expect("fk listed");
        assert!(fk.definition.contains("\n  REFERENCES customers(id) ON DELETE"), "{}", fk.definition);
        assert!(orders.size_bytes.is_some() && orders.indexes.iter().all(|i| i.size_bytes.is_some()));
        eprintln!("{}", orders.ddl.as_ref().unwrap());

        // A statement that moves the session's schema is noticed; switching
        // back keeps the rest of the search_path.
        apply(&conn, "CREATE SCHEMA IF NOT EXISTS jnana_live_schema").await;
        one(&conn, "SET search_path TO jnana_live_schema, public", 10).await;
        assert_eq!(conn.current_schema().as_deref(), Some("jnana_live_schema"));
        assert_eq!(conn.schema_switch_sql("public"), "SET search_path TO public, jnana_live_schema");
        step("switch back", conn.set_current_schema("public")).await.expect("switch back");
        assert_eq!(conn.current_schema().as_deref(), Some("public"));
        assert_eq!(conn.search_path().as_deref(), Some("public, jnana_live_schema"));
        apply(&conn, "DROP SCHEMA jnana_live_schema").await;

        // DML affected count
        apply(&conn, "CREATE TEMP TABLE jnana_t (a int)").await;
        let r = apply(&conn, "INSERT INTO jnana_t SELECT generate_series(1, 5)").await;
        assert_eq!(affected(&r), 5);

        // Transactions: BEGIN opens, rollback() closes and undoes.
        assert!(!conn.in_transaction());
        one(&conn, "BEGIN", 10).await;
        assert!(conn.in_transaction());
        let r = one(&conn, "DELETE FROM jnana_t WHERE a <= 2", 10).await;
        assert_eq!(affected(&r), 2);
        // A truncated fetch inside a transaction must not abort it.
        let r = one(&conn, "SELECT * FROM orders", 10).await;
        assert!(rows(&r).truncated);
        // Inside the transaction, EXPLAIN ANALYZE of DML is allowed (and rolled back below).
        let plan = explain(&conn, "DELETE FROM jnana_t WHERE a = 3", true).await.expect("analyze in txn");
        assert!(plan.analyzed && plan.root.op == "ModifyTable", "{:?}", plan.root.op);
        step("rollback", conn.rollback(open_txn(&conn))).await.expect("rollback");
        assert!(!conn.in_transaction());
        let r = one(&conn, "SELECT count(*) FROM jnana_t", 10).await;
        assert_eq!(rows(&r).cell(0, 0), Some("5"));
        one(&conn, "START TRANSACTION", 10).await;
        assert!(conn.in_transaction());
        step("commit", conn.commit(open_txn(&conn))).await.expect("commit");
        assert!(!conn.in_transaction());

        // Statement at cursor
        let src = "SELECT 1 AS a;\nSELECT 2 AS b;";
        let (range, r) = step("statement_at", conn.run_statement_at(src, 18, 10, RunRequest::you()))
            .await
            .ran()
            .flatten()
            .expect("statement");
        assert_eq!(&src[range], "SELECT 2 AS b");
        assert_eq!(rows(&r).cell(0, 0), Some("2"));
        step("close", conn.close()).await;
    });
}

#[test]
fn live_mysql() {
    if !enabled() {
        return;
    }
    block_on(async {
        let conn = exercise(Case {
            engine: Engine::MySql,
            typed_select: "SELECT id, email, created_at FROM customers ORDER BY id LIMIT 3",
            expected_kinds: &[ValueKind::Number, ValueKind::Text, ValueKind::Temporal],
            zero_rows: "SELECT id, email FROM customers WHERE 1 = 0",
            missing_table: "SELECT * FROM no_such_table",
            error_code: "1146",
            big_select: "SELECT * FROM orders",
            sleep: "SELECT SLEEP(30)",
            ping: "SELECT 1",
            schema: "shop",
            table: "customers",
        })
        .await;

        apply(&conn, "CREATE TEMPORARY TABLE jnana_t (a int)").await;
        let r = apply(&conn, "INSERT INTO jnana_t VALUES (1), (2), (3), (4), (5)").await;
        assert_eq!(affected(&r), 5);

        assert!(!conn.in_transaction());
        one(&conn, "START TRANSACTION", 10).await;
        assert!(conn.in_transaction());
        let r = one(&conn, "DELETE FROM jnana_t WHERE a <= 2", 10).await;
        assert_eq!(affected(&r), 2);
        step("rollback", conn.rollback(open_txn(&conn))).await.expect("rollback");
        assert!(!conn.in_transaction());
        let r = one(&conn, "SELECT count(*) FROM jnana_t", 10).await;
        assert_eq!(rows(&r).cell(0, 0), Some("5"));
        step("close", conn.close()).await;
    });
}

/// Confirm commits (autocommit off): what the server said of a failed read
/// can still be read, or is told where Jnana's ROLLBACK emptied it, and no
/// transaction stays open.
#[test]
fn live_mysql_diagnostics_after_a_failed_read() {
    if !enabled() {
        return;
    }
    block_on(async {
        let mut p = profile(Engine::MySql);
        p.confirm_commits = true;
        let conn = step("connect", Connection::open(p, ActivityLog::default())).await.expect("connect");
        // A statement the server couldn't parse opened nothing: no ROLLBACK,
        // so its list is the server's own.
        let r = one(&conn, "SELECT 1 +", 10).await;
        assert!(matches!(r.outcome, Outcome::Error(_)), "{r:?}");
        let r = one(&conn, "SHOW WARNINGS", 10).await;
        assert_eq!(rows(&r).cell(0, 1), Some("1064"), "{r:?}");
        assert_eq!(rows(&one(&conn, "SHOW ERRORS", 10).await).cell(0, 1), Some("1064"), "asking empties nothing");
        // A read that may have locked a table is rolled back, and what the
        // server had listed is told.
        let r = one(&conn, "SELECT * FROM no_such_table", 10).await;
        assert!(matches!(r.outcome, Outcome::Error(_)), "{r:?}");
        let r = one(&conn, "SHOW WARNINGS", 10).await;
        let told = r.note.as_deref().unwrap_or_default();
        assert!(rows(&r).row_count() > 0 || told.contains("Error 1146"), "{r:?}");
        let r = one(&conn, "SELECT 1", 10).await;
        assert!(r.note.is_none(), "{r:?}");
        assert!(!conn.in_transaction());
        step("close", conn.close()).await;
    });
}

/// PostgreSQL rolls the transaction back when PREPARE TRANSACTION fails (as
/// with prepared transactions off, the server's default): told as rolled
/// back, never as unknown. A server with them on prepares it instead.
#[test]
fn live_a_failed_prepare_transaction_is_rolled_back() {
    if !enabled() {
        return;
    }
    block_on(async {
        let conn = connected(Engine::Postgres).await;
        script(&conn, "BEGIN", 0).await;
        script(&conn, "CREATE TEMP TABLE jnana_prep (a int)", 0).await;
        let open = conn.snapshot().txn.expect("open").id;
        let mut events = conn.sessions().remove(0).events();
        let r = one(&conn, "PREPARE TRANSACTION 'jnana_prep'", 0).await;
        if matches!(r.outcome, Outcome::Error(_)) {
            let seen = typed(&drain(&mut events));
            assert!(seen.iter().any(|e| matches!(e, SessionEvent::TxnRolledBack { txn, .. } if *txn == open)), "{seen:?}");
            assert!(!seen.iter().any(|e| matches!(e, SessionEvent::TxnEndedUnseen(_))), "{seen:?}");
            assert!(!conn.in_transaction());
        } else {
            one(&conn, "ROLLBACK PREPARED 'jnana_prep'", 0).await;
        }
        step("close", conn.close()).await;
    });
}

/// PURGE BINARY LOGS and MariaDB's CACHE INDEX commit nothing: the same
/// transaction goes on with its write, unseen by a second session; DDL still
/// commits. With autocommit off too (confirm commits).
#[test]
fn live_mysql_a_listed_statement_that_commits_nothing_keeps_the_transaction() {
    if !enabled() {
        return;
    }
    block_on(async {
        let other = connected(Engine::MySql).await;
        apply(&other, "DROP TABLE IF EXISTS jnana_kept, jnana_kept_ddl").await;
        apply(&other, "CREATE TABLE jnana_kept (a int)").await;
        for confirm in [false, true] {
            let mut p = profile(Engine::MySql);
            p.confirm_commits = confirm;
            let conn = step("connect", Connection::open(p, ActivityLog::default())).await.expect("connect");
            one(&conn, "START TRANSACTION", 10).await;
            one(&conn, "INSERT INTO jnana_kept VALUES (1)", 10).await;
            let open = conn.snapshot().txn.expect("open").id;
            // PURGE commits on neither server (it may be refused here: no
            // privilege, no binary log); CACHE INDEX not on MariaDB.
            let mut kept = vec!["PURGE BINARY LOGS BEFORE '2000-01-01 00:00:00'"];
            if conn.sessions().remove(0).server_info().version.contains("MariaDB") {
                kept.push("CACHE INDEX jnana_kept IN default");
            }
            for sql in kept {
                let r = one(&conn, sql, 10).await;
                let t = conn.snapshot().txn.expect("still open");
                assert_eq!((t.id, t.writes.len()), (open, 1), "{sql}: {r:?}");
                assert!(!r.note.as_deref().unwrap_or_default().contains("committed"), "{sql}: {r:?}");
                assert_eq!(rows(&one(&other, "SELECT count(*) FROM jnana_kept", 10).await).cell(0, 0), Some("0"), "{sql}");
                commit_open(&other).await;
            }
            let r = one(&conn, "CREATE TABLE jnana_kept_ddl (a int)", 10).await;
            assert!(!conn.in_transaction(), "{r:?}");
            apply(&other, "DROP TABLE jnana_kept_ddl").await;
            apply(&other, "DELETE FROM jnana_kept").await;
            step("close", conn.close()).await;
        }
        apply(&other, "DROP TABLE jnana_kept").await;
        step("close", other.close()).await;
    });
}

/// LOCK TABLES commits first, also with autocommit off, where a transaction
/// may be open again afterwards: the next one. UNLOCK TABLES with nothing
/// locked commits nothing.
#[test]
fn live_mysql_lock_tables_commits_and_unlock_without_a_lock_does_not() {
    if !enabled() {
        return;
    }
    block_on(async {
        let other = connected(Engine::MySql).await;
        apply(&other, "DROP TABLE IF EXISTS jnana_lock").await;
        apply(&other, "CREATE TABLE jnana_lock (a int)").await;
        let mut p = profile(Engine::MySql);
        p.confirm_commits = true;
        let conn = step("connect", Connection::open(p, ActivityLog::default())).await.expect("connect");
        one(&conn, "INSERT INTO jnana_lock VALUES (1)", 10).await;
        let open = conn.snapshot().txn.expect("waits for Commit").id;
        one(&conn, "UNLOCK TABLES", 10).await;
        assert_eq!(conn.snapshot().txn.map(|t| (t.id, t.writes.len())), Some((open, 1)), "nothing was locked");
        let mut events = conn.sessions().remove(0).events();
        one(&conn, "LOCK TABLES jnana_lock READ", 10).await;
        let seen = typed(&drain(&mut events));
        assert!(seen.iter().any(|e| matches!(e, SessionEvent::TxnCommitted(t) if *t == open)), "{seen:?}");
        assert_eq!(rows(&one(&other, "SELECT count(*) FROM jnana_lock", 10).await).cell(0, 0), Some("1"));
        commit_open(&other).await;
        one(&conn, "UNLOCK TABLES", 10).await;
        if let Some(t) = conn.snapshot().txn {
            assert!(t.id != open && t.writes.is_empty(), "{t:?}");
            step("roll back", conn.rollback(t.id)).await.expect("rollback");
        }
        let seen = typed(&drain(&mut events));
        assert!(!seen.iter().any(|e| matches!(e, SessionEvent::TxnRolledBack { txn, .. } if *txn == open)), "{seen:?}");
        step("close", conn.close()).await;
        apply(&other, "DROP TABLE jnana_lock").await;
        step("close", other.close()).await;
    });
}

/// With Confirm commits and nothing open, a statement of the committing list
/// leaves no transaction standing, so SET GLOBAL after it isn't refused
/// (1192) for one.
#[test]
fn live_mysql_a_listed_statement_with_nothing_open_leaves_nothing_open() {
    if !enabled() {
        return;
    }
    block_on(async {
        let mut p = profile(Engine::MySql);
        p.confirm_commits = true;
        let conn = step("connect", Connection::open(p, ActivityLog::default())).await.expect("connect");
        apply(&conn, "DROP TABLE IF EXISTS jnana_none").await;
        apply(&conn, "CREATE TABLE jnana_none (a int)").await;
        for sql in ["UNLOCK TABLES", "CACHE INDEX jnana_none IN default", "LOAD INDEX INTO CACHE jnana_none"] {
            let r = one(&conn, sql, 10).await;
            assert!(!conn.in_transaction(), "{sql}: {r:?}");
        }
        // Refused only for lack of the privilege, never for a transaction.
        let r = one(&conn, "SET GLOBAL read_only = 0", 10).await;
        if let Outcome::Error(said) = &r.outcome {
            assert!(!said.contains("1192"), "{said}");
        }
        apply(&conn, "DROP TABLE jnana_none").await;
        step("close", conn.close()).await;
    });
}

/// SET PASSWORD (to the same one) and SET DEFAULT ROLE commit what is open,
/// with Confirm commits and without, and say so.
#[test]
fn live_mysql_set_password_and_set_default_role_say_they_committed() {
    if !enabled() {
        return;
    }
    block_on(async {
        let other = connected(Engine::MySql).await;
        apply(&other, "DROP TABLE IF EXISTS jnana_setp").await;
        apply(&other, "CREATE TABLE jnana_setp (a int)").await;
        let password = profile(Engine::MySql).password;
        for confirm in [false, true] {
            let mut p = profile(Engine::MySql);
            p.confirm_commits = confirm;
            let conn = step("connect", Connection::open(p, ActivityLog::default())).await.expect("connect");
            let mariadb = conn.sessions().remove(0).server_info().version.contains("MariaDB");
            let set_password = if mariadb { format!("SET PASSWORD = PASSWORD('{password}')") } else { format!("SET PASSWORD = '{password}'") };
            let set_role = if mariadb { "SET DEFAULT ROLE NONE".to_string() } else { format!("SET DEFAULT ROLE NONE TO {}", profile(Engine::MySql).user) };
            for (saved, sql) in [set_password, set_role].into_iter().enumerate() {
                one(&conn, "START TRANSACTION", 10).await;
                one(&conn, "INSERT INTO jnana_setp VALUES (1)", 10).await;
                let r = one(&conn, &sql, 10).await;
                assert_eq!(r.note.as_deref(), Some("This statement committed the open transaction (1 write)."), "{sql}: {r:?}");
                assert!(!conn.in_transaction(), "{sql}");
                let count = (usize::from(confirm) * 2 + saved + 1).to_string();
                assert_eq!(rows(&one(&other, "SELECT count(*) FROM jnana_setp", 10).await).cell(0, 0), Some(count.as_str()), "{sql}");
                commit_open(&other).await;
            }
            step("close", conn.close()).await;
        }
        apply(&other, "DROP TABLE jnana_setp").await;
        step("close", other.close()).await;
    });
}

/// A Stop that lands on the COMMIT itself proves nothing on MySQL and
/// MariaDB: whenever it isn't a success, it is told as unknown, never as
/// rolled back. Swept over delays, so some cancels land inside the COMMIT.
#[test]
fn live_mysql_a_stopped_commit_is_never_said_to_be_rolled_back() {
    if !enabled() {
        return;
    }
    block_on(async {
        let conn = step("connect", Connection::open(profile(Engine::MySql), ActivityLog::default())).await.expect("connect");
        apply(&conn, "DROP TABLE IF EXISTS jnana_stop_commit").await;
        apply(&conn, "CREATE TABLE jnana_stop_commit (id int)").await;
        for id in 0..1500u64 {
            one(&conn, "START TRANSACTION", 10).await;
            one(&conn, &format!("INSERT INTO jnana_stop_commit VALUES ({id})"), 10).await;
            let commit = if id % 2 == 0 { "COMMIT" } else { "COMMIT AND CHAIN" };
            let (handle, done) = conn.s1().start_script(commit, 10, RunRequest::you());
            tokio::time::sleep(Duration::from_micros(id % 50 * 40)).await;
            let _ = step("cancel", handle.cancel()).await;
            let out = step("stopped", done).await.expect("ran").ran().expect("ran");
            if let Outcome::Error(said) | Outcome::Unknown(said) = &out[0].outcome {
                assert!(!said.contains("rolled the changes back"), "{commit} {id}: {said}");
            }
            if let Some(t) = conn.s1().snapshot().txn {
                step("roll back", conn.s1().rollback(t.id)).await.ok();
            }
        }
        apply(&conn, "DROP TABLE jnana_stop_commit").await;
        step("close", conn.close()).await;
    });
}

/// Oracle's private temporary tables are made, emptied and dropped without a
/// commit: the open transaction goes on with its count of writes, and nothing
/// says it was committed. ON COMMIT PRESERVE DEFINITION AS SELECT does commit.
#[test]
fn live_oracle_a_private_temporary_table_commits_nothing() {
    if !enabled() || !oracle_up() {
        return;
    }
    block_on(async {
        let other = connected(Engine::Oracle).await;
        let _ = apply(&other, "DROP TABLE jnana_ptt_kept PURGE").await;
        done(&other, "CREATE TABLE jnana_ptt_kept (a int)").await;
        let conn = connected(Engine::Oracle).await;
        one(&conn, "INSERT INTO jnana_ptt_kept VALUES (1)", 10).await;
        let open = conn.snapshot().txn.expect("open").id;
        for ddl in [
            "CREATE PRIVATE TEMPORARY TABLE ora$ptt_jnana (a int)",
            "TRUNCATE TABLE ora$ptt_jnana",
            "DROP TABLE ora$ptt_jnana",
        ] {
            let r = one(&conn, ddl, 10).await;
            assert!(!matches!(r.outcome, Outcome::Error(_) | Outcome::Unknown(_)), "{ddl}: {r:?}");
            assert!(!r.note.as_deref().unwrap_or_default().contains("committed"), "{ddl}: {:?}", r.note);
            let t = conn.snapshot().txn.expect("still open");
            assert_eq!((t.id, t.writes.len()), (open, 1), "{ddl}");
        }
        assert_eq!(rows(&one(&other, "SELECT count(*) FROM jnana_ptt_kept", 10).await).cell(0, 0), Some("0"));
        commit_open(&other).await;
        let r = one(&conn, "CREATE PRIVATE TEMPORARY TABLE ora$ptt_jnana ON COMMIT PRESERVE DEFINITION AS SELECT 1 a FROM dual", 10).await;
        assert!(r.note.as_deref().unwrap_or_default().contains("committed the open transaction"), "{r:?}");
        assert!(!conn.in_transaction());
        assert_eq!(rows(&one(&other, "SELECT count(*) FROM jnana_ptt_kept", 10).await).cell(0, 0), Some("1"));
        commit_open(&other).await;
        step("close", conn.close()).await;
        done(&other, "DROP TABLE jnana_ptt_kept PURGE").await;
        step("close", other.close()).await;
    });
}

/// Oracle commits before a DDL runs, also one that then fails: the words, the
/// session's events and what a second session reads agree. A statement that
/// doesn't parse commits nothing.
#[test]
fn live_oracle_a_failed_ddl_is_told_as_the_server_left_it() {
    if !enabled() || !oracle_up() {
        return;
    }
    block_on(async {
        let other = connected(Engine::Oracle).await;
        let _ = apply(&other, "DROP TABLE jnana_ddl_failed PURGE").await;
        done(&other, "CREATE TABLE jnana_ddl_failed (a int)").await;
        let conn = connected(Engine::Oracle).await;
        // (statement, whether the server commits first; `None`: its choice.)
        for (ddl, commits) in [
            ("CREATE TABLE jnana_ddl_failed (a int)", Some(true)),
            ("CREATE TABLE (", Some(false)),
            ("DROP TABLE jnana_no_such_table", None),
        ] {
            done(&other, "DELETE FROM jnana_ddl_failed").await;
            one(&conn, "INSERT INTO jnana_ddl_failed VALUES (1)", 10).await;
            let open = conn.snapshot().txn.expect("open").id;
            let mut events = conn.sessions().remove(0).events();
            let r = one(&conn, ddl, 10).await;
            let said = error(&r).to_string();
            let saved = rows(&one(&other, "SELECT count(*) FROM jnana_ddl_failed", 10).await).cell(0, 0) == Some("1");
            commit_open(&other).await;
            if let Some(commits) = commits {
                assert_eq!(saved, commits, "{ddl}: {said}");
            }
            let seen = typed(&drain(&mut events));
            let told = "The earlier changes were committed when this statement began; the statement itself failed.";
            assert_eq!(said.ends_with(told), saved, "{ddl}: {said}");
            assert!(!said.contains("unknown") && !r.note.as_deref().unwrap_or_default().contains("committed"), "{ddl}: {said} {:?}", r.note);
            assert_eq!(seen.iter().any(|e| matches!(e, SessionEvent::TxnCommitted(t) if *t == open)), saved, "{ddl}: {seen:?}");
            assert!(!seen.iter().any(|e| matches!(e, SessionEvent::TxnEndedUnseen(_) | SessionEvent::TxnRolledBack { .. })), "{ddl}: {seen:?}");
            assert_eq!(conn.snapshot().txn.map(|t| t.id), (!saved).then_some(open), "{ddl}");
            if let Some(t) = conn.snapshot().txn {
                step("roll back", conn.rollback(t.id)).await.expect("rollback");
            }
        }
        step("close", conn.close()).await;
        done(&other, "DROP TABLE jnana_ddl_failed PURGE").await;
        step("close", other.close()).await;
    });
}

/// A Stop that landed as a statement ended leaves its flag set: Jnana's own
/// question about the transaction is still sent and answered, so a private
/// temporary table made next is not said to have committed.
#[cfg(feature = "test-support")]
#[test]
fn live_oracle_a_late_stop_keeps_no_question_of_jnanas_unsent() {
    if !enabled() || !oracle_up() {
        return;
    }
    block_on(async {
        let other = connected(Engine::Oracle).await;
        let _ = apply(&other, "DROP TABLE jnana_flag PURGE").await;
        done(&other, "CREATE TABLE jnana_flag (a int)").await;
        let conn = connected(Engine::Oracle).await;
        one(&conn, "INSERT INTO jnana_flag VALUES (1)", 10).await;
        let open = conn.snapshot().txn.expect("open").id;
        conn.sessions().remove(0).leave_a_late_stop_for_test();
        let r = one(&conn, "CREATE PRIVATE TEMPORARY TABLE ora$ptt_flag (a int)", 10).await;
        let note = r.note.as_deref().unwrap_or_default();
        assert!(!note.contains("committed") && !note.contains("Jnana asks"), "{r:?}");
        assert_eq!(conn.snapshot().txn.map(|t| t.id), Some(open));
        step("roll back", conn.rollback(open)).await.expect("rollback");
        assert_eq!(rows(&one(&other, "SELECT count(*) FROM jnana_flag", 10).await).cell(0, 0), Some("0"));
        commit_open(&other).await;
        step("close", conn.close()).await;
        done(&other, "DROP TABLE jnana_flag PURGE").await;
        step("close", other.close()).await;
    });
}

/// A Stop that reaches Oracle as a DDL finishes, then ROLLBACK at once: a
/// rollback is claimed only where the earlier change really is gone. Swept
/// over delays, so some breaks come late.
#[test]
fn live_oracle_a_rollback_after_a_late_stop_claims_only_what_happened() {
    if !enabled() || !oracle_up() {
        return;
    }
    block_on(async {
        let other = connected(Engine::Oracle).await;
        let _ = apply(&other, "DROP TABLE jnana_ls PURGE").await;
        let _ = apply(&other, "DROP TABLE jnana_ls_ddl PURGE").await;
        done(&other, "CREATE TABLE jnana_ls (id int)").await;
        let conn = connected(Engine::Oracle).await;
        for id in 0..200u64 {
            one(&conn, &format!("INSERT INTO jnana_ls VALUES ({id})"), 10).await;
            let ddl = "CREATE TABLE jnana_ls_ddl (a int)";
            let Gated::NeedsConfirmation(asked) = gated(&conn, ddl).await else { panic!("the DDL asks first") };
            let (handle, ran) = conn.s1().start_script(ddl, 10, RunRequest::with_token(Some(asked.token)));
            tokio::time::sleep(Duration::from_millis(id % 40)).await;
            let _ = step("cancel", handle.cancel()).await;
            let _ = step("stopped", ran).await.expect("ran").ran();
            let rolled = match conn.snapshot().txn {
                Some(t) => step("rollback", conn.rollback(t.id)).await.is_ok(),
                None => false,
            };
            if rolled {
                let sql = format!("SELECT count(*) FROM jnana_ls WHERE id = {id}");
                assert_eq!(rows(&one(&other, &sql, 10).await).cell(0, 0), Some("0"), "{id}: told rolled back");
                commit_open(&other).await;
            }
            let _ = apply(&other, "DROP TABLE jnana_ls_ddl PURGE").await;
        }
        step("close", conn.close()).await;
        done(&other, "DROP TABLE jnana_ls PURGE").await;
        step("close", other.close()).await;
    });
}

/// Oracle's commit before a DDL can be refused (a deferred constraint): that
/// rolls the transaction back, and is told so, never as committed.
#[test]
fn live_oracle_a_refused_commit_before_a_ddl_is_told_rolled_back() {
    if !enabled() || !oracle_up() {
        return;
    }
    block_on(async {
        let other = connected(Engine::Oracle).await;
        for sql in ["DROP TABLE jnana_dc_child PURGE", "DROP TABLE jnana_dc_parent PURGE", "DROP TABLE jnana_dc_new PURGE"] {
            let _ = apply(&other, sql).await;
        }
        done(&other, "CREATE TABLE jnana_dc_parent (id int PRIMARY KEY)").await;
        done(&other, "CREATE TABLE jnana_dc_child (id int REFERENCES jnana_dc_parent DEFERRABLE INITIALLY DEFERRED)").await;
        let conn = connected(Engine::Oracle).await;
        one(&conn, "INSERT INTO jnana_dc_child VALUES (1)", 10).await;
        let open = conn.snapshot().txn.expect("open").id;
        let mut events = conn.sessions().remove(0).events();
        let r = one(&conn, "CREATE TABLE jnana_dc_new (a int)", 10).await;
        let said = error(&r).to_string();
        assert!(said.contains("ORA-02091"), "{said}");
        assert!(!said.contains("committed") && !said.contains("unknown"), "{said}");
        assert!(!r.note.as_deref().unwrap_or_default().contains("committed"), "{:?}", r.note);
        let seen = typed(&drain(&mut events));
        assert!(seen.iter().any(|e| matches!(e, SessionEvent::TxnRolledBack { txn, .. } if *txn == open)), "{seen:?}");
        assert!(!seen.iter().any(|e| matches!(e, SessionEvent::TxnCommitted(_) | SessionEvent::TxnEndedUnseen(_))), "{seen:?}");
        assert!(!conn.in_transaction(), "nothing to commit");
        assert_eq!(rows(&one(&other, "SELECT count(*) FROM jnana_dc_child", 10).await).cell(0, 0), Some("0"));
        commit_open(&other).await;
        step("close", conn.close()).await;
        done(&other, "DROP TABLE jnana_dc_child PURGE").await;
        done(&other, "DROP TABLE jnana_dc_parent PURGE").await;
        step("close", other.close()).await;
    });
}

/// A stop (1317) can be the implicit commit's own: with the transaction gone,
/// neither "committed" nor "rolled back" is claimed.
#[test]
fn live_mysql_a_stopped_alter_claims_nothing_it_cannot_prove() {
    if !enabled() {
        return;
    }
    block_on(async {
        let conn = step("connect", Connection::open(profile(Engine::MySql), ActivityLog::default())).await.expect("connect");
        let other = step("connect", Connection::open(profile(Engine::MySql), ActivityLog::default())).await.expect("connect");
        apply(&conn, "DROP TABLE IF EXISTS jnana_stop_a, jnana_alter_b").await;
        apply(&conn, "CREATE TABLE jnana_stop_a (a int)").await;
        apply(&conn, "CREATE TABLE jnana_alter_b (a int)").await;
        // Holds the metadata lock the ALTER waits for.
        one(&other, "START TRANSACTION", 10).await;
        one(&other, "SELECT * FROM jnana_alter_b", 10).await;
        one(&conn, "START TRANSACTION", 10).await;
        one(&conn, "INSERT INTO jnana_stop_a VALUES (1)", 10).await;
        // It commits the open transaction by itself, so it asks first.
        let alter = "ALTER TABLE jnana_alter_b ADD c int";
        let Gated::NeedsConfirmation(asked) = gated(&conn, alter).await else { panic!("the ALTER asks first") };
        let (handle, done) = conn.s1().start_script(alter, 10, RunRequest::with_token(Some(asked.token)));
        tokio::time::sleep(Duration::from_millis(1000)).await;
        step("cancel", handle.cancel()).await.expect("cancel");
        let r = step("stopped", done).await.expect("ran").ran().expect("ran");
        let said = error(&r[0]);
        assert!(said.contains("check what was saved"), "{said}");
        assert!(!said.contains("were committed") && !said.contains("rolled"), "{said}");
        assert!(!conn.in_transaction());
        commit_open(&other).await;
        let r = one(&other, "SELECT count(*) FROM jnana_stop_a", 10).await;
        assert_eq!(rows(&r).cell(0, 0), Some("1"));
        commit_open(&other).await;
        apply(&conn, "DROP TABLE jnana_stop_a, jnana_alter_b").await;
        step("close", conn.close()).await;
        step("close", other.close()).await;
    });
}

/// Whether the Oracle container answers; its tests are skipped otherwise.
fn oracle_up() -> bool {
    let p = profile(Engine::Oracle);
    let up = std::net::ToSocketAddrs::to_socket_addrs(&(p.host.as_str(), p.port))
        .ok()
        .and_then(|mut a| a.next())
        .is_some_and(|a| std::net::TcpStream::connect_timeout(&a, Duration::from_secs(1)).is_ok());
    if !up {
        eprintln!("skipped: Oracle is not running on {}:{} (docker start oracle)", p.host, p.port);
    }
    up
}

#[test]
fn live_oracle() {
    if !enabled() || !oracle_up() {
        return;
    }
    block_on(async {
        let conn = exercise(Case {
            engine: Engine::Oracle,
            typed_select: "SELECT id, email, created_at FROM customers ORDER BY id FETCH FIRST 3 ROWS ONLY",
            expected_kinds: &[ValueKind::Number, ValueKind::Text, ValueKind::Temporal],
            zero_rows: "SELECT id, email FROM customers WHERE 1 = 0",
            missing_table: "SELECT * FROM no_such_table",
            error_code: "ORA-00942",
            big_select: "SELECT * FROM customers",
            sleep: "BEGIN DBMS_SESSION.SLEEP(6); END;",
            ping: "SELECT 1 FROM dual",
            schema: "JNANA",
            table: "CUSTOMERS",
        })
        .await;

        // DML opens a transaction; rollback() closes it and undoes the change.
        assert!(!conn.in_transaction());
        let r = one(&conn, "UPDATE customers SET balance = -1 WHERE id <= 5", 10).await;
        assert_eq!(affected(&r), 5);
        assert!(conn.in_transaction());
        step("rollback", conn.rollback(open_txn(&conn))).await.expect("rollback");
        assert!(!conn.in_transaction());
        let r = one(&conn, "SELECT count(*) FROM customers WHERE balance = -1", 10).await;
        assert_eq!(rows(&r).cell(0, 0), Some("0"));
        step("close", conn.close()).await;
    });
}

/// A session killed from elsewhere shows up as `is_alive() == false`.
async fn detects_dropped_session(engine: Engine, kill: impl Fn(&str) -> String) {
    let log = ActivityLog::default();
    let victim = step("connect", Connection::open(profile(engine), log.clone())).await.expect("connect");
    let killer = step("connect", Connection::open(profile(engine), log)).await.expect("connect");
    assert!(victim.is_alive());
    let mut events = victim.s1_events();
    let r = one(&killer, &kill(&victim.info.session_id), 10).await;
    assert!(!matches!(r.outcome, Outcome::Error(_)), "{r:?}");
    tokio::time::sleep(Duration::from_millis(300)).await;
    let r = one(&victim, "SELECT 1", 10).await;
    // Sent on the dead session: its outcome is unknown, and it is not retried.
    assert!(matches!(r.outcome, Outcome::Unknown(_)), "{r:?}");
    assert_eq!(r.error_kind, Some(ErrorKind::OutcomeUnknown), "{r:?}");
    assert!(victim.is_alive(), "reconnected in place");
    let seen = drain(&mut events);
    let lost: Vec<_> = typed(&seen).into_iter().filter(|e| matches!(e, SessionEvent::SessionLost { .. })).collect();
    assert!(
        matches!(lost.as_slice(), [SessionEvent::SessionLost { epoch, txn: None, in_flight: Some(InFlight::Unknown { statement }), .. }]
            if *epoch == Epoch::FIRST && statement == "SELECT 1"),
        "one loss: {seen:?}"
    );
    let reconnected: Vec<_> = typed(&seen).into_iter().filter(|e| matches!(e, SessionEvent::Reconnected { .. })).collect();
    assert!(
        matches!(reconnected.as_slice(), [SessionEvent::Reconnected { epoch, not_restored }] if epoch.get() == 2 && not_restored.is_empty()),
        "one notice: {seen:?}"
    );
    // Lost, reconnecting, then connected again.
    let links: Vec<Link> = states(&seen).iter().map(|s| s.link).collect();
    assert!(links.contains(&Link::Lost) && links.contains(&Link::Reconnecting), "{links:?}");
    assert_eq!(links.last(), Some(&Link::Connected));
    let old_session = victim.server_info().session_id;
    assert_ne!(old_session, victim.info.session_id);
    // An explicit reconnect still works, with yet another session.
    step("reconnect", victim.reconnect()).await.expect("reconnect");
    assert!(victim.is_alive());
    assert_ne!(victim.server_info().session_id, old_session);
    let r = one(&victim, "SELECT 3", 10).await;
    assert_eq!(rows(&r).cell(0, 0), Some("3"));
    assert!(victim.tracer.log.since(0).iter().any(|e| e.sql.starts_with("-- reconnect")));
    // An ordinary server error is classified as such.
    let r = one(&victim, "SELECT * FROM no_such_table", 10).await;
    assert_eq!(r.error_kind, Some(jnana_db::ErrorKind::Server));
    assert!(victim.is_alive());
    step("close", killer.close()).await;
}

#[test]
fn live_dropped_sessions() {
    if !enabled() {
        return;
    }
    block_on(async {
        detects_dropped_session(Engine::Postgres, |pid| format!("SELECT pg_terminate_backend({pid})")).await;
        detects_dropped_session(Engine::MySql, |id| format!("KILL {id}")).await;
    });
}

/// 100,000-row fetch per engine, collected and streamed (D5). Debug build;
/// `cargo run --release -p jnana-db --example fetch_timing` for release numbers.
#[test]
fn live_fetch_timing() {
    if !enabled() {
        return;
    }
    const N: usize = 100_000;
    let queries = [
        (Engine::Postgres, "SELECT * FROM orders LIMIT 100000"),
        (Engine::MySql, "SELECT * FROM orders LIMIT 100000"),
        (Engine::Oracle, "SELECT c.* FROM customers c CROSS JOIN (SELECT LEVEL FROM dual CONNECT BY LEVEL <= 5)"),
    ];
    block_on(async {
        for (engine, sql) in queries {
            if engine == Engine::Oracle && !oracle_up() {
                continue;
            }
            let conn = step("connect", Connection::open(profile(engine), ActivityLog::default())).await.expect("connect");
            let started = Instant::now();
            let r = tokio::time::timeout(Duration::from_secs(120), conn.run_script(sql, N, RunRequest::you()))
                .await
                .expect("collect")
                .ran()
                .expect("ran");
            let collect = started.elapsed();
            let rs = rows(&r[0]);
            assert_eq!(rs.row_count(), N);

            let (tx, mut rx) = tokio::sync::mpsc::channel(32);
            let runner = conn.clone();
            let started = Instant::now();
            let task = jnana_db::spawn(async move { runner.run_streaming(sql, N, RunRequest::you(), tx).await });
            let (mut first, mut cells) = (None, 0usize);
            while let Some(ev) = step("stream event", rx.recv()).await {
                if let StreamEvent::Rows { cells: c, .. } = ev {
                    first.get_or_insert_with(|| started.elapsed());
                    cells += c.len();
                }
            }
            step("stream end", task).await.unwrap();
            let stream = started.elapsed();
            assert_eq!(cells, N * rs.columns.len());
            eprintln!(
                "TIMING {:<10} {} rows x {} cols: collect {} ({:.0} rows/s); stream first rows {} total {}",
                engine.label(),
                jnana_db::fmt::count(N as u64),
                rs.columns.len(),
                jnana_db::fmt::duration(collect),
                N as f64 / collect.as_secs_f64(),
                first.map(jnana_db::fmt::duration).unwrap_or_default(),
                jnana_db::fmt::duration(stream),
            );
            step("close", conn.close()).await;
        }
    });
}


/// Table queries (filters, sort, limit, paging, count) and grid edits
/// (one edit transaction, rolled back on any error) on a scratch table of
/// each engine.
async fn table_query_and_edits(engine: Engine, target: jnana_db::sql::TableRef, create: &[&str], drop: &str) {
    use jnana_db::sql::{Filter, FilterOp, RowChange, TableQuery, table_count_query, table_query, table_query_page};
    let conn = step("connect", Connection::open(profile(engine), ActivityLog::default())).await.expect("connect");
    let _ = apply(&conn, drop).await;
    for sql in create {
        let r = apply(&conn, sql).await;
        assert!(!matches!(r.outcome, Outcome::Error(_)), "{r:?}");
    }

    // Columns as the server reports them, from the plain table query.
    let mut q = TableQuery::default();
    let r = one(&conn, &table_query(engine, &target, &q), 100).await;
    let columns = rows(&r).columns.clone();
    assert_eq!(rows(&r).row_count(), 3);
    let name = |i: usize| columns[i].name.clone();
    let ty = |i: usize| columns[i].type_name.clone();

    // Filters and sort, typed literals.
    q.filters = vec![
        Filter::new(name(1), ty(1), FilterOp::Eq, "paid"),
        Filter::new(name(2), ty(2), FilterOp::Gt, "10"),
    ];
    q.sorts = vec![(name(2), true)];
    let r = one(&conn, &table_query(engine, &target, &q), 100).await;
    let rs = rows(&r);
    assert_eq!(rs.row_count(), 2, "{}", r.sql);
    assert_eq!(rs.cell(0, 0), Some("3"));
    let r = one(&conn, &table_count_query(engine, &target, &q), 10).await;
    assert_eq!(rows(&r).cell(0, 0), Some("2"));
    let r = one(&conn, &table_query_page(engine, &target, &q, 1, 100), 100).await;
    assert_eq!(rows(&r).row_count(), 1);
    q.filters = vec![Filter::new(name(1), ty(1), FilterOp::Contains, "AI")];
    let r = one(&conn, &table_query(engine, &target, &q), 100).await;
    assert_eq!(rows(&r).row_count(), 3, "contains is case-insensitive: {}", r.sql);

    // Update, delete and insert in one transaction.
    let key = |id: &str| vec![Some(id.to_string())];
    let changes = vec![
        RowChange::Update { key: key("1"), values: vec![(1, Some("cancelled".into()))] },
        RowChange::Delete { key: key("2") },
        RowChange::Insert { values: vec![(0, Some("4".into())), (1, Some("it's new".into())), (2, Some("58.22".into()))] },
    ];
    let applied = step("apply", conn.apply_edits(&target, &columns, &[0], &changes)).await.expect("apply edits");
    assert_eq!(applied.statements, 3);
    assert!(!conn.in_transaction());
    // The updated and the inserted row come back as the server has them.
    assert_eq!(applied.unread, None);
    let read: Vec<_> = applied
        .saved
        .iter()
        .map(|s| (s.change, s.cells.as_ref().and_then(|c| c.get(1).cloned().flatten()).map(String::from)))
        .collect();
    assert_eq!(read, [(0, Some("cancelled".to_string())), (2, Some("it's new".to_string()))]);
    let all = TableQuery { sorts: vec![(name(0), false)], ..TableQuery::default() };
    let r = one(&conn, &table_query(engine, &target, &all), 100).await;
    let rs = rows(&r);
    let ids: Vec<_> = (0..rs.row_count()).map(|i| rs.cell(i, 0).unwrap_or_default().to_string()).collect();
    assert_eq!(ids, ["1", "3", "4"]);
    assert_eq!(rs.cell(0, 1), Some("cancelled"));
    assert_eq!(rs.cell(2, 1), Some("it's new"));

    // A failing statement rolls back the ones before it.
    let changes = vec![
        RowChange::Update { key: key("3"), values: vec![(1, Some("refunded".into()))] },
        RowChange::Insert { values: vec![(0, Some("1".into())), (1, Some("dup".into())), (2, Some("1".into()))] },
    ];
    let err = step("apply failing", conn.apply_edits(&target, &columns, &[0], &changes)).await.expect_err("duplicate key");
    eprintln!("{}: {err:#}", engine.label());
    assert!(!conn.in_transaction());
    let r = one(&conn, &table_query(engine, &target, &all), 100).await;
    assert_eq!(rows(&r).cell(1, 1), Some("paid"), "rolled back");

    // A row that is gone fails the whole change.
    let changes = vec![RowChange::Delete { key: key("99") }];
    let err = step("apply missing", conn.apply_edits(&target, &columns, &[0], &changes)).await.expect_err("no row");
    assert!(format!("{err:#}").contains("matched no row"), "{err:#}");

    let _ = apply(&conn, drop).await;
    step("close", conn.close()).await;
}

/// The grid's edit transaction (docs/PHASE32.md) on a scratch table: an
/// edit is read back and unseen by others until COMMIT; a failure rolls all
/// of it back; a savepoint undoes; an agent stays out of the user's changes;
/// an ended transaction is never written to.
async fn edit_transaction(engine: Engine, target: jnana_db::sql::TableRef, create: &str, drop: &str) {
    use jnana_db::sql::{RowChange, TableQuery, table_query};
    use jnana_db::{AgentNote, EditBy, EditFailureKind};
    let conn = step("connect", Connection::open(profile(engine), ActivityLog::default())).await.expect("connect");
    let other = step("connect", Connection::open(profile(engine), ActivityLog::default())).await.expect("connect");
    let _ = apply(&conn, drop).await;
    let r = apply(&conn, create).await;
    assert!(!matches!(r.outcome, Outcome::Error(_)), "{r:?}");
    let name = target.qualified(engine);
    for id in 1..=3 {
        apply(&conn, &format!("INSERT INTO {name} (id, status) VALUES ({id}, 'new')")).await;
    }
    let shown = one(&conn, &table_query(engine, &target, &TableQuery::default()), 100).await;
    let columns = rows(&shown).columns.clone();
    commit_open(&conn).await;
    let key = |id: &str| vec![Some(id.to_string())];
    let update = |id: &str, to: &str| RowChange::Update { key: key(id), values: vec![(1, Some(to.to_string()))] };
    let insert = |id: &str| RowChange::Insert { values: vec![(0, Some(id.to_string())), (1, Some("added".to_string()))] };
    let plan = async |change: RowChange| conn.edit_plan(&target, &columns, &[0], &[change]).await.expect("plan");
    let status = async |of: &Connection, id: u32| {
        let r = one(of, &format!("SELECT status FROM {name} WHERE id = {id}"), 5).await;
        let v = rows(&r).cell(0, 0).map(str::to_string);
        commit_open(of).await;
        v
    };
    let user = conn.s1();

    // Run, read back, unseen by others; then COMMIT.
    let txn = step("begin", user.begin_edits(None)).await.expect("begin");
    assert_eq!(step("begin again", user.begin_edits(None)).await, Ok(txn), "the one already open");
    let applied = step("run", user.run_edits(txn, &plan(update("1", "paid")).await, Some(1), None)).await.expect("run");
    assert_eq!(applied.saved[0].cells.as_ref().and_then(|c| c[1].as_deref()), Some("paid"), "the server's row");
    assert_eq!(status(&other, 1).await.as_deref(), Some("new"), "not committed");
    step("commit", user.commit_edits(txn, None)).await.expect("commit");
    assert_eq!(status(&other, 1).await.as_deref(), Some("paid"));

    // A failure rolls all of it back.
    let txn = step("begin", user.begin_edits(None)).await.expect("begin");
    step("run", user.run_edits(txn, &plan(update("2", "paid")).await, Some(1), None)).await.expect("run");
    let failed = step("duplicate", user.run_edits(txn, &plan(insert("1")).await, Some(2), None)).await.expect_err("duplicate key");
    assert_eq!((failed.kind, failed.change), (EditFailureKind::Refused, Some(0)), "{failed}");
    assert!(!conn.in_transaction(), "rolled back");
    assert_eq!(status(&other, 2).await.as_deref(), Some("new"));
    let ended = step("after", user.run_edits(txn, &plan(update("2", "paid")).await, None, None)).await.expect_err("ended");
    assert_eq!(ended.kind, EditFailureKind::Ended);

    // A savepoint undoes the later action alone.
    let agent_edit = || EditBy { agent: Some(AgentNote { name: "Test".into(), ..Default::default() }), ..Default::default() };
    let txn = step("begin", user.begin_edits(None)).await.expect("begin");
    step("run", user.run_edits(txn, &plan(update("2", "kept")).await, Some(1), None)).await.expect("run");
    step("delete", user.run_edits(txn, &plan(RowChange::Delete { key: key("3") }).await, Some(2), None)).await.expect("delete");
    step("undo", user.undo_to(txn, 2, "delete of 1 row", None)).await.expect("undo");
    // Only what an undo rolled back runs again as a replay: an agent's replay
    // of anything else is refused beside the user's changes.
    let replay = || EditBy { replay: true, ..agent_edit() };
    let other_plan = plan(update("1", "unseen")).await;
    let refused = step("not a replay", user.run_edits(txn, &other_plan, Some(3), replay())).await.expect_err("never ran here");
    assert_eq!(refused.kind, EditFailureKind::NotRun);
    step("replay", user.run_edits(txn, &plan(RowChange::Delete { key: key("3") }).await, Some(3), replay())).await.expect("rolled back by the undo");
    let refused = step("once", user.run_edits(txn, &plan(RowChange::Delete { key: key("3") }).await, Some(4), replay())).await.expect_err("once");
    assert_eq!(refused.kind, EditFailureKind::NotRun);
    step("undo again", user.undo_to(txn, 3, "delete of 1 row", None)).await.expect("undo");
    step("commit", user.commit_edits(txn, None)).await.expect("commit");
    assert_eq!((status(&other, 2).await.as_deref(), status(&other, 3).await.as_deref()), (Some("kept"), Some("new")));

    // A function of its own: one future of both outgrows a test's stack.
    Box::pin(edit_transaction_owners(&conn, &other, &target, &columns)).await;

    let _ = apply(&conn, drop).await;
    step("close", conn.close()).await;
    step("close", other.close()).await;
}

/// [`edit_transaction`]'s second half: whose edit it is, how it ends and what
/// is told.
async fn edit_transaction_owners(conn: &Connection, other: &Connection, target: &jnana_db::sql::TableRef, columns: &[jnana_db::Column]) {
    use jnana_db::sql::RowChange;
    use jnana_db::{AgentNote, EditBy, EditFailureKind};
    let engine = conn.engine();
    let name = target.qualified(engine);
    let key = |id: &str| vec![Some(id.to_string())];
    let update = |id: &str, to: &str| RowChange::Update { key: key(id), values: vec![(1, Some(to.to_string()))] };
    let insert = |id: &str| RowChange::Insert { values: vec![(0, Some(id.to_string())), (1, Some("added".to_string()))] };
    let plan = async |change: RowChange| conn.edit_plan(target, columns, &[0], &[change]).await.expect("plan");
    let status = async |of: &Connection, id: u32| {
        let r = one(of, &format!("SELECT status FROM {name} WHERE id = {id}"), 5).await;
        let v = rows(&r).cell(0, 0).map(str::to_string);
        commit_open(of).await;
        v
    };
    let user = conn.s1();
    let agent_edit = || EditBy { agent: Some(AgentNote { name: "Test".into(), ..Default::default() }), ..Default::default() };

    // An agent never edits on top of the user's changes, and nothing of
    // theirs is touched by the refusal.
    let agent = agent_edit;
    let txn = step("begin", user.begin_edits(None)).await.expect("begin");
    step("run", user.run_edits(txn, &plan(update("1", "mine")).await, None, None)).await.expect("run");
    let refused = step("agent", user.run_edits(txn, &plan(update("2", "theirs")).await, None, agent())).await.expect_err("not the agent's");
    assert_eq!(refused.kind, EditFailureKind::NotRun);
    let refused = step("agent commit", user.commit_edits(txn, agent())).await.expect_err("not the agent's");
    assert_eq!(refused.kind, EditFailureKind::NotRun);
    assert!(conn.in_transaction());
    step("roll back", user.roll_back_edits(txn, None)).await.expect("roll back");
    assert_eq!(status(&other, 1).await.as_deref(), Some("paid"));

    // Undoing the only action leaves nothing counted, and nothing "not
    // counted" (Oracle gives the transaction its id at the SAVEPOINT); the
    // agent closes it as its own, also where the user had edited in it and
    // undone that.
    let mut events = conn.sessions().remove(0).events();
    for users_first in [false, true] {
        let txn = step("begin", user.begin_edits(if users_first { EditBy::default() } else { agent_edit() })).await.expect("begin");
        let counted = |c: &Connection| c.snapshot().txn.map(|t| (t.writes.len(), t.uncounted()));
        if users_first {
            step("run", user.run_edits(txn, &plan(update("2", "back")).await, Some(1), None)).await.expect("run");
            step("undo", user.undo_to(txn, 1, "update of 1 row", None)).await.expect("undo");
        } else {
            step("run", user.run_edits(txn, &plan(update("2", "back")).await, Some(1), agent_edit())).await.expect("run");
            assert_eq!(counted(&conn), Some((1, false)));
            step("undo", user.undo_to(txn, 1, "update of 1 row", agent_edit())).await.expect("undo");
        }
        assert_eq!(counted(&conn), Some((0, false)), "the user's first: {users_first}");
        step("close", user.roll_back_edits(txn, agent_edit())).await.expect("close");
        let seen = wait_for(&mut events, "the end", |e| matches!(e, SessionEvent::TxnRolledBack { txn: t, .. } if *t == txn)).await;
        assert!(
            seen.iter().any(|e| matches!(e, SessionEvent::TxnRolledBack { cause: RollbackCause::Agent, statements: 0, txn: t, .. } if *t == txn)),
            "{seen:?}"
        );
    }

    // A rollback is told as whoever asked for it, never as a failure.
    for (by, cause) in [(agent_edit(), RollbackCause::Agent), (EditBy::default(), RollbackCause::User)] {
        let agents = by.agent.is_some();
        let txn = step("begin", user.begin_edits(by.clone())).await.expect("begin");
        let plan = plan(update("2", "back")).await;
        step("run", user.run_edits(txn, &plan, Some(1), by.clone())).await.expect("run");
        step("roll back", user.roll_back_edits(txn, by)).await.expect("roll back");
        let seen = wait_for(&mut events, "the end", |e| matches!(e, SessionEvent::TxnRolledBack { txn: t, .. } if *t == txn)).await;
        assert!(seen.iter().any(|e| matches!(e, SessionEvent::TxnRolledBack { cause: c, .. } if *c == cause)), "the agent's: {agents}, {seen:?}");
    }
    let txn = step("agent begin", user.begin_edits(agent())).await.expect("its own");
    step("agent run", user.run_edits(txn, &plan(update("1", "agent")).await, None, agent())).await.expect("run");
    step("agent commit", user.commit_edits(txn, agent())).await.expect("commit");

    // A stop rolls back; a transaction that isn't an edit's is refused.
    let txn = step("begin", user.begin_edits(None)).await.expect("begin");
    step("stop", user.stop_edits(txn)).await.expect("nothing to cancel");
    let stopped = step("stopped", user.run_edits(txn, &plan(update("1", "no")).await, None, None)).await.expect_err("stopped");
    assert_eq!(stopped.kind, EditFailureKind::Stopped);
    assert!(!conn.in_transaction());
    one(&conn, &format!("UPDATE {name} SET status = 'typed' WHERE id = 3"), 1).await;
    let refused = step("foreign", user.begin_edits(None)).await.expect_err("a transaction is open");
    assert_eq!(refused.kind, EditFailureKind::NotRun);
    commit_open(&conn).await;

    // An agent's replay after an Undo that fails takes all of the edit back,
    // and says nothing of the transaction going on.
    let txn = step("begin", user.begin_edits(None)).await.expect("begin");
    step("run", user.run_edits(txn, &plan(insert("9")).await, Some(1), None)).await.expect("run");
    step("undo", user.undo_to(txn, 1, "insert of 1 row", None)).await.expect("undo");
    let users = RowChange::Insert { values: vec![(0, Some("9".to_string())), (1, Some("users".to_string()))] };
    step("the user's", user.run_edits(txn, &plan(users).await, Some(2), None)).await.expect("run");
    let replayed = EditBy { replay: true, replay_of: agent_edit().agent, ..Default::default() };
    let failed = step("replay", user.run_edits(txn, &plan(insert("9")).await, Some(3), replayed)).await.expect_err("duplicate key");
    assert!(!failed.error.contains("goes on"), "{failed}");
    assert!(!conn.in_transaction(), "rolled back");
}

/// What one engine's scratch objects are for [`edit_transaction_hard_cases`].
struct Scratch {
    engine: Engine,
    schema: &'static str,
    /// `(id int primary key, status text not null, total numeric(10,2),
    /// note text)`, named `jnana_edit_hard`.
    create: &'static [&'static str],
    /// `(a, b, primary key (a, b))`, named `jnana_edit_pairs`, and the
    /// statement that fills it with (1, 1..=1500).
    pairs: &'static str,
    fill: &'static str,
    drop: &'static [&'static str],
}

/// The plan's hard cases for the edit transaction (docs/PHASE32.md): what
/// triggers and rounding made of a value before COMMIT, a row that is gone,
/// batched deletes by a composite key, a deadlock, a stop while waiting on
/// another's lock, and a call that is dropped.
async fn edit_transaction_hard_cases(s: Scratch) {
    use jnana_db::EditFailureKind;
    use jnana_db::sql::{RowChange, TableQuery, TableRef, table_query};
    let conn = step("connect", Connection::open(profile(s.engine), ActivityLog::default())).await.expect("connect");
    let other = step("connect", Connection::open(profile(s.engine), ActivityLog::default())).await.expect("connect");
    for sql in s.drop {
        let _ = apply(&conn, sql).await;
    }
    for sql in s.create.iter().chain([&s.pairs, &s.fill]) {
        let r = apply(&conn, sql).await;
        assert!(!matches!(r.outcome, Outcome::Error(_)), "{r:?}");
    }
    let named = |name: &str| {
        let name = if s.engine == Engine::Oracle { name.to_uppercase() } else { name.to_string() };
        TableRef::new(s.schema, &name)
    };
    let hard = named("jnana_edit_hard");
    let pairs = named("jnana_edit_pairs");
    let table = hard.qualified(s.engine);
    for id in 1..=4 {
        apply(&conn, &format!("INSERT INTO {table} (id, status, total) VALUES ({id}, 'new', 1)")).await;
    }
    let shown = one(&conn, &table_query(s.engine, &hard, &TableQuery::default()), 100).await;
    let columns = rows(&shown).columns.clone();
    commit_open(&conn).await;
    let key = |id: &str| vec![Some(id.to_string())];
    let set = |id: &str, column: usize, to: &str| RowChange::Update { key: key(id), values: vec![(column, Some(to.to_string()))] };
    let plan = async |changes: Vec<RowChange>| conn.edit_plan(&hard, &columns, &[0], &changes).await.expect("plan");
    let user = conn.s1();

    // The server's value, rounding and trigger included, before COMMIT.
    let txn = step("begin", user.begin_edits(None)).await.expect("begin");
    let applied = step("run", user.run_edits(txn, &plan(vec![set("1", 2, "1.005")]).await, Some(1), None)).await.expect("run");
    let cells = applied.saved[0].cells.as_ref().expect("read back");
    assert_eq!((cells[2].as_deref().map(|v| v.starts_with("1.01")), cells[3].as_deref()), (Some(true), Some("by trigger")), "{cells:?}");

    // A row another session deleted: a failure, whatever the engine counts.
    apply(&other, &format!("DELETE FROM {table} WHERE id = 4")).await;
    let gone = step("gone", user.run_edits(txn, &plan(vec![set("4", 1, "late")]).await, Some(2), None)).await.expect_err("the row is gone");
    assert_eq!((gone.kind, gone.change), (EditFailureKind::Refused, Some(0)), "{gone}");
    assert!(gone.error.contains("changed or deleted"), "{gone}");
    assert!(!conn.in_transaction());

    // A deadlock: one of the two is told, and its changes are rolled back.
    let txn = step("begin", user.begin_edits(None)).await.expect("begin");
    step("run", user.run_edits(txn, &plan(vec![set("1", 1, "mine")]).await, None, None)).await.expect("run");
    one(&other, &format!("UPDATE {table} SET status = 'theirs' WHERE id = 2"), 1).await;
    let their_sql = format!("UPDATE {table} SET status = 'theirs' WHERE id = 1");
    let cross = plan(vec![set("2", 1, "mine")]).await;
    // Oracle rolls back only the victim's statement: theirs still holds row
    // 2 until it is rolled back, which "mine" is waiting for.
    let their_side = async {
        let ran = step("theirs", other.run_script(&their_sql, 1, RunRequest::you())).await;
        if matches!(&ran, Gated::Ran(results) if matches!(results[0].outcome, Outcome::Error(_)))
            && let Some(t) = other.snapshot().txn
        {
            step("their rollback", other.rollback(t.id)).await.expect("rollback");
        }
        ran
    };
    let (theirs, mine) = tokio::join!(their_side, async {
        tokio::time::sleep(Duration::from_millis(500)).await;
        step("mine", user.run_edits(txn, &cross, None, None)).await
    });
    match mine {
        Err(failure) => {
            assert_eq!(failure.kind, EditFailureKind::Deadlock, "{failure}");
            assert!(!conn.in_transaction(), "all of it rolled back");
        }
        Ok(_) => {
            let Gated::Ran(results) = theirs else { panic!("their update: {theirs:?}") };
            assert!(matches!(results[0].outcome, Outcome::Error(_)), "one of the two is the victim: {results:?}");
            step("roll back", user.roll_back_edits(txn, None)).await.expect("roll back");
        }
    }
    if let Some(t) = other.snapshot().txn {
        step("their rollback", other.rollback(t.id)).await.expect("rollback");
    }

    // Waiting on another's lock, then Stop: rolled back.
    one(&other, &format!("UPDATE {table} SET status = 'locked' WHERE id = 3"), 1).await;
    let txn = step("begin", user.begin_edits(None)).await.expect("begin");
    let blocked = plan(vec![set("3", 1, "waits")]).await;
    let (stopped, ()) = tokio::join!(step("blocked", user.run_edits(txn, &blocked, None, None)), async {
        tokio::time::sleep(Duration::from_millis(500)).await;
        user.stop_edits(txn).await.expect("cancelled");
    });
    assert_eq!(stopped.expect_err("stopped").kind, EditFailureKind::Stopped);
    assert!(!conn.in_transaction());

    // A dropped call commits nothing.
    let txn = step("begin", user.begin_edits(None)).await.expect("begin");
    let mut events = conn.events();
    let dropped = tokio::time::timeout(Duration::from_millis(500), user.run_edits(txn, &blocked, None, None)).await;
    assert!(dropped.is_err(), "still waiting on the lock: {dropped:?}");
    let t = other.snapshot().txn.expect("their lock").id;
    step("their rollback", other.rollback(t)).await.expect("rollback");
    step("commit", user.commit_edits(txn, None)).await.expect_err("nothing of a dropped call is committed");
    // Oracle's cut session is lost and replaced; sqlx keeps the others.
    if s.engine == Engine::Oracle {
        s1_replaced(&mut events).await;
    }
    drop(events);
    let user = conn.s1();

    // 1,200 rows go by composite key in two statements; one missing fails all.
    let listed = one(&conn, &table_query(s.engine, &pairs, &TableQuery::default()), 10).await;
    let pair_columns = rows(&listed).columns.clone();
    commit_open(&conn).await;
    let delete = |from: u32, to: u32| (from..=to).map(|b| RowChange::Delete { key: vec![Some("1".into()), Some(b.to_string())] }).collect::<Vec<_>>();
    let count = async || {
        let r = one(&other, &format!("SELECT COUNT(*) FROM {}", pairs.qualified(s.engine)), 5).await;
        let v = rows(&r).cell(0, 0).map(str::to_string);
        commit_open(&other).await;
        v
    };
    let with_missing = conn.edit_plan(&pairs, &pair_columns, &[0, 1], &delete(302, 1501)).await.expect("plan");
    assert_eq!(with_missing.steps.len(), 2);
    let txn = step("begin", user.begin_edits(None)).await.expect("begin");
    let missing = step("delete", user.run_edits(txn, &with_missing, Some(1), None)).await.expect_err("one row isn't there");
    assert_eq!((missing.kind, missing.change), (EditFailureKind::Refused, None), "{missing}");
    assert_eq!(count().await.as_deref(), Some("1500"));
    let all = conn.edit_plan(&pairs, &pair_columns, &[0, 1], &delete(1, 1200)).await.expect("plan");
    let txn = step("begin", user.begin_edits(None)).await.expect("begin");
    step("delete", user.run_edits(txn, &all, Some(1), None)).await.expect("delete");
    step("commit", user.commit_edits(txn, None)).await.expect("commit");
    assert_eq!(count().await.as_deref(), Some("300"));

    for sql in s.drop {
        let _ = apply(&conn, sql).await;
    }
    step("close", conn.close()).await;
    step("close", other.close()).await;
}

#[test]
fn live_edit_transaction_hard_cases() {
    if !enabled() {
        return;
    }
    block_on(async {
        edit_transaction_hard_cases(Scratch {
            engine: Engine::Postgres,
            schema: "public",
            create: &[
                "CREATE TABLE jnana_edit_hard (id int PRIMARY KEY, status text NOT NULL, total numeric(10,2), note text)",
                "CREATE OR REPLACE FUNCTION jnana_edit_note() RETURNS trigger LANGUAGE plpgsql AS $$ BEGIN NEW.note := 'by trigger'; RETURN NEW; END $$",
                "CREATE TRIGGER jnana_edit_note BEFORE UPDATE ON jnana_edit_hard FOR EACH ROW EXECUTE FUNCTION jnana_edit_note()",
            ],
            pairs: "CREATE TABLE jnana_edit_pairs (a int, b int, PRIMARY KEY (a, b))",
            fill: "INSERT INTO jnana_edit_pairs SELECT 1, g FROM generate_series(1, 1500) g",
            drop: &["DROP TABLE IF EXISTS jnana_edit_hard", "DROP TABLE IF EXISTS jnana_edit_pairs", "DROP FUNCTION IF EXISTS jnana_edit_note"],
        })
        .await;
        edit_transaction_hard_cases(Scratch {
            engine: Engine::MySql,
            schema: "shop",
            create: &[
                "CREATE TABLE jnana_edit_hard (id int PRIMARY KEY, status varchar(20) NOT NULL, total decimal(10,2), note varchar(20))",
                "CREATE TRIGGER jnana_edit_note BEFORE UPDATE ON jnana_edit_hard FOR EACH ROW SET NEW.note = 'by trigger'",
            ],
            pairs: "CREATE TABLE jnana_edit_pairs (a int, b int, PRIMARY KEY (a, b))",
            // MariaDB stops a recursion after 1,000 steps: 750 numbers, twice.
            fill: "INSERT INTO jnana_edit_pairs (a, b) WITH RECURSIVE s(n) AS (SELECT 1 UNION ALL SELECT n + 1 FROM s WHERE n < 750) SELECT 1, n FROM s UNION ALL SELECT 1, n + 750 FROM s",
            drop: &["DROP TABLE IF EXISTS jnana_edit_hard", "DROP TABLE IF EXISTS jnana_edit_pairs"],
        })
        .await;
        if !oracle_up() {
            return;
        }
        edit_transaction_hard_cases(Scratch {
            engine: Engine::Oracle,
            schema: "JNANA",
            create: &[
                "CREATE TABLE jnana_edit_hard (id NUMBER PRIMARY KEY, status VARCHAR2(20) NOT NULL, total NUMBER(10,2), note VARCHAR2(20))",
                "CREATE OR REPLACE TRIGGER jnana_edit_note BEFORE UPDATE ON jnana_edit_hard FOR EACH ROW BEGIN :NEW.note := 'by trigger'; END;",
            ],
            pairs: "CREATE TABLE jnana_edit_pairs (a NUMBER, b NUMBER, PRIMARY KEY (a, b))",
            fill: "INSERT INTO jnana_edit_pairs SELECT 1, LEVEL FROM dual CONNECT BY LEVEL <= 1500",
            drop: &["DROP TABLE jnana_edit_hard", "DROP TABLE jnana_edit_pairs"],
        })
        .await;
    });
}

/// Oracle: no answer is ever taken for another statement's. After a server's
/// error, a call dropped in flight, a stream dropped mid-fetch and a cancel,
/// each of several SELECTs gets its own answer. Only the dropped call costs
/// the session (it is replaced).
#[test]
fn live_oracle_cut_exchange() {
    use jnana_db::sql::{RowChange, TableQuery, TableRef, table_query};
    if !enabled() || !oracle_up() {
        return;
    }
    block_on(async {
        let conn = step("connect", Connection::open(profile(Engine::Oracle), ActivityLog::default())).await.expect("connect");
        let other = step("connect", Connection::open(profile(Engine::Oracle), ActivityLog::default())).await.expect("connect");
        scratch(&conn, Engine::Oracle, "jnana_cut").await;
        let own = async |after: &str| {
            for n in 11..15 {
                assert_eq!(count(&conn, &format!("SELECT {n} FROM dual")).await, n.to_string(), "after {after}");
            }
            assert_eq!(count(&conn, "SELECT v FROM jnana_cut WHERE id = 2").await, "2", "after {after}");
        };

        let epoch = conn.snapshot().epoch;
        let refused = one(&conn, "SELECT * FROM jnana_no_such_table", 10).await;
        assert!(error(&refused).contains("ORA-00942"), "{refused:?}");
        own("a server's error").await;
        assert_eq!(conn.snapshot().epoch, epoch, "a server's error is a whole answer");

        // An edit waiting on another's row lock, its future dropped.
        let target = TableRef::new("JNANA", "JNANA_CUT");
        let shown = one(&conn, &table_query(Engine::Oracle, &target, &TableQuery::default()), 10).await;
        let columns = rows(&shown).columns.clone();
        let change = RowChange::Update { key: vec![Some("1".into())], values: vec![(1, Some("5".into()))] };
        let plan = conn.edit_plan(&target, &columns, &[0], &[change]).await.expect("plan");
        one(&other, "UPDATE jnana_cut SET v = 9 WHERE id = 1", 0).await;
        let user = conn.s1();
        let txn = step("begin", user.begin_edits(None)).await.expect("begin");
        let mut events = conn.events();
        let dropped = tokio::time::timeout(Duration::from_millis(500), user.run_edits(txn, &plan, None, None)).await;
        assert!(dropped.is_err(), "still waiting on the lock: {dropped:?}");
        commit_open(&other).await;
        step("commit", user.commit_edits(txn, None)).await.expect_err("nothing of a dropped call is committed");
        s1_replaced(&mut events).await;
        drop(events);
        let kept = conn.s1();
        assert!(!Arc::ptr_eq(&kept, &user), "the cut session was replaced");
        own("a dropped call").await;
        assert_eq!(count(&other, "SELECT v FROM jnana_cut WHERE id = 1").await, "9", "the dropped update is not there");

        if oracle_alter_system(&conn).await {
            let sql = "SELECT level, RPAD('x', 200, 'x') FROM dual CONNECT BY level <= 2000000";
            for drop_handle in [true, false] {
                let (tx, mut rx) = tokio::sync::mpsc::channel(64);
                let (handle, done) = conn.s1().start_streaming(sql, 2_000_000, RunRequest::you(), tx);
                while let Some(ev) = step("first rows", rx.recv()).await {
                    if matches!(ev, StreamEvent::Rows { .. }) {
                        break;
                    }
                }
                let handle = if drop_handle {
                    drop(handle);
                    None
                } else {
                    step("cancel", handle.cancel()).await.expect("cancel");
                    Some(handle)
                };
                while step("the stream ends", rx.recv()).await.is_some() {}
                let _ = step("run done", done).await;
                drop(handle);
                own(if drop_handle { "a dropped stream" } else { "a cancel" }).await;
            }
            assert!(Arc::ptr_eq(&kept, &conn.s1()), "a cancel keeps the session");
        } else {
            eprintln!("Oracle: skipped the dropped stream and the cancel (no ALTER SYSTEM)");
        }

        one(&conn, "DROP TABLE jnana_cut", 0).await;
        step("close", conn.close()).await;
        step("close", other.close()).await;
    });
}

/// A killed session, a deferred constraint refused at COMMIT and a failed
/// read in the middle of an edit, each on the engines that have them.
#[test]
fn live_edit_transaction_lost_refused_and_read() {
    if !enabled() {
        return;
    }
    use jnana_db::EditFailureKind;
    use jnana_db::sql::{RowChange, TableQuery, TableRef, table_query};
    block_on(async {
        for engine in [Engine::Postgres, Engine::MySql, Engine::Oracle] {
            if engine == Engine::Oracle && !oracle_up() {
                continue;
            }
            let (schema, name, create) = match engine {
                Engine::Postgres => ("public", "jnana_edit_lost", "CREATE TABLE jnana_edit_lost (id int PRIMARY KEY, status text UNIQUE DEFERRABLE INITIALLY DEFERRED)"),
                Engine::MySql => ("shop", "jnana_edit_lost", "CREATE TABLE jnana_edit_lost (id int PRIMARY KEY, status varchar(20))"),
                Engine::Oracle => ("JNANA", "JNANA_EDIT_LOST", "CREATE TABLE jnana_edit_lost (id NUMBER PRIMARY KEY, status VARCHAR2(20) UNIQUE DEFERRABLE INITIALLY DEFERRED)"),
            };
            let drop = if engine == Engine::Oracle { "DROP TABLE jnana_edit_lost" } else { "DROP TABLE IF EXISTS jnana_edit_lost" };
            let conn = step("connect", Connection::open(profile(engine), ActivityLog::default())).await.expect("connect");
            let other = step("connect", Connection::open(profile(engine), ActivityLog::default())).await.expect("connect");
            let _ = apply(&conn, drop).await;
            apply(&conn, create).await;
            let target = TableRef::new(schema, name);
            let table = target.qualified(engine);
            for (id, status) in [(1, "a"), (2, "b")] {
                apply(&conn, &format!("INSERT INTO {table} (id, status) VALUES ({id}, '{status}')")).await;
            }
            let shown = one(&conn, &table_query(engine, &target, &TableQuery::default()), 10).await;
            let columns = rows(&shown).columns.clone();
            commit_open(&conn).await;
            let change = |id: &str, to: &str| RowChange::Update { key: vec![Some(id.into())], values: vec![(1, Some(to.into()))] };
            let plan = async |c: RowChange| conn.edit_plan(&target, &columns, &[0], &[c]).await.expect("plan");
            let status = async |id: u32| {
                let r = one(&other, &format!("SELECT status FROM {table} WHERE id = {id}"), 5).await;
                let v = rows(&r).cell(0, 0).map(str::to_string);
                commit_open(&other).await;
                v
            };
            let user = conn.s1();

            // A deferred constraint: refused at COMMIT, nothing changed.
            if engine != Engine::MySql {
                let txn = step("begin", user.begin_edits(None)).await.expect("begin");
                step("run", user.run_edits(txn, &plan(change("2", "a")).await, None, None)).await.expect("checked at commit");
                let refused = step("commit", user.commit_edits(txn, None)).await.expect_err("duplicate");
                assert_eq!(refused.kind, EditFailureKind::CommitRefused, "{refused}");
                assert!(!conn.in_transaction());
                assert_eq!(status(2).await.as_deref(), Some("b"));
            }

            // A failed read mid-edit costs no edit (PostgreSQL would abort).
            let txn = step("begin", user.begin_edits(None)).await.expect("begin");
            step("run", user.run_edits(txn, &plan(change("1", "kept")).await, Some(1), None)).await.expect("run");
            let bad = if engine == Engine::Oracle { "SELECT 1/0 FROM dual" } else { "SELECT * FROM jnana_no_such_table" };
            let r = one(&conn, bad, 5).await;
            assert!(matches!(r.outcome, Outcome::Error(_)), "{r:?}");
            step("commit", user.commit_edits(txn, None)).await.expect("commit");
            assert_eq!(status(1).await.as_deref(), Some("kept"));

            // The session is killed: the server rolled back, and it's told.
            if engine != Engine::Oracle {
                let txn = step("begin", user.begin_edits(None)).await.expect("begin");
                step("run", user.run_edits(txn, &plan(change("1", "lost")).await, None, None)).await.expect("run");
                let id = user.server_session_id().expect("its server id");
                let kill = if engine == Engine::Postgres { format!("SELECT pg_terminate_backend({id})") } else { format!("KILL {id}") };
                one(&other, &kill, 5).await;
                commit_open(&other).await;
                tokio::time::sleep(Duration::from_millis(500)).await;
                let lost = step("after", user.run_edits(txn, &plan(change("2", "lost")).await, None, None)).await.expect_err("lost");
                assert!(matches!(lost.kind, EditFailureKind::ConnectionLost | EditFailureKind::Ended), "{lost:?}");
                assert_eq!(status(1).await.as_deref(), Some("kept"));
            }

            let _ = apply(&other, drop).await;
            step("close", conn.close()).await;
            step("close", other.close()).await;
        }
    });
}

#[test]
fn live_edit_transaction() {
    if !enabled() {
        return;
    }
    use jnana_db::sql::TableRef;
    block_on(async {
        edit_transaction(
            Engine::Postgres,
            TableRef::new("public", "jnana_edit_txn"),
            "CREATE TABLE jnana_edit_txn (id int PRIMARY KEY, status text NOT NULL)",
            "DROP TABLE IF EXISTS jnana_edit_txn",
        )
        .await;
        edit_transaction(
            Engine::MySql,
            TableRef::new("shop", "jnana_edit_txn"),
            "CREATE TABLE jnana_edit_txn (id int PRIMARY KEY, status varchar(20) NOT NULL)",
            "DROP TABLE IF EXISTS jnana_edit_txn",
        )
        .await;
        if !oracle_up() {
            return;
        }
        edit_transaction(
            Engine::Oracle,
            TableRef::new("JNANA", "JNANA_EDIT_TXN"),
            "CREATE TABLE jnana_edit_txn (id NUMBER PRIMARY KEY, status VARCHAR2(20) NOT NULL)",
            "DROP TABLE jnana_edit_txn",
        )
        .await;
    });
}

#[test]
fn live_table_query_and_edits() {
    if !enabled() {
        return;
    }
    use jnana_db::sql::TableRef;
    block_on(async {
        table_query_and_edits(
            Engine::Postgres,
            TableRef::new("public", "jnana_edit_test"),
            &[
                "CREATE TABLE jnana_edit_test (id int PRIMARY KEY, status text NOT NULL, total numeric(12,2))",
                "INSERT INTO jnana_edit_test VALUES (1, 'paid', 5), (2, 'paid', 20), (3, 'paid', 30)",
            ],
            "DROP TABLE IF EXISTS jnana_edit_test",
        )
        .await;
        table_query_and_edits(
            Engine::MySql,
            TableRef::new("shop", "jnana_edit_test"),
            &[
                "CREATE TABLE jnana_edit_test (id int PRIMARY KEY, status varchar(40) NOT NULL, total decimal(12,2))",
                "INSERT INTO jnana_edit_test VALUES (1, 'paid', 5), (2, 'paid', 20), (3, 'paid', 30)",
            ],
            "DROP TABLE IF EXISTS jnana_edit_test",
        )
        .await;
        if !oracle_up() {
            return;
        }
        table_query_and_edits(
            Engine::Oracle,
            TableRef::new("JNANA", "JNANA_EDIT_TEST"),
            &[
                "CREATE TABLE jnana_edit_test (id NUMBER PRIMARY KEY, status VARCHAR2(40) NOT NULL, total NUMBER(12,2))",
                "INSERT INTO jnana_edit_test VALUES (1, 'paid', 5)",
                "INSERT INTO jnana_edit_test VALUES (2, 'paid', 20)",
                "INSERT INTO jnana_edit_test VALUES (3, 'paid', 30)",
            ],
            "DROP TABLE jnana_edit_test",
        )
        .await;
    });
}

/// A row inserted without its key: PostgreSQL returns it and MySQL or MariaDB
/// say it in the reply, so it is read back; Oracle doesn't, and says so.
async fn server_made_keys(engine: Engine, target: jnana_db::sql::TableRef, create: &str, drop: &str) {
    use jnana_db::sql::{RowChange, TableQuery, table_query};
    let conn = step("connect", Connection::open(profile(engine), ActivityLog::default())).await.expect("connect");
    let _ = apply(&conn, drop).await;
    let r = apply(&conn, create).await;
    assert!(!matches!(r.outcome, Outcome::Error(_)), "{r:?}");
    let r = one(&conn, &table_query(engine, &target, &TableQuery::default()), 10).await;
    let columns = rows(&r).columns.clone();
    // The amount is rounded by the server, the time made by it.
    let changes = [RowChange::Insert { values: vec![(1, Some("new".into())), (2, Some("1.005".into()))] }];
    let applied = step("apply", conn.apply_edits(&target, &columns, &[0], &changes)).await.expect("apply edits");
    assert_eq!(applied.unread, None);
    let saved = &applied.saved[0];
    if engine == Engine::Oracle {
        assert_eq!((&saved.key, &saved.cells), (&None, &None), "the key is the server's and unsaid");
    } else {
        assert_eq!(saved.key, Some(vec![Some("1".to_string())]));
        assert_eq!(saved.cells.as_ref().expect("read back")[2].as_deref(), Some("1.01"));
    }

    // An update by that key, read back as the table query shows the row.
    let changes = [RowChange::Update { key: vec![Some("1".into())], values: vec![(2, Some("2.005".into()))] }];
    let applied = step("apply", conn.apply_edits(&target, &columns, &[0], &changes)).await.expect("apply edits");
    assert_eq!(applied.unread, None);
    let shown = one(&conn, &table_query(engine, &target, &TableQuery::default()), 10).await;
    assert_eq!(applied.saved[0].cells.as_ref().expect("read back"), &rows(&shown).cells);
    let _ = apply(&conn, drop).await;
    step("close", conn.close()).await;
}

#[test]
fn live_saved_rows_with_server_made_keys() {
    if !enabled() {
        return;
    }
    use jnana_db::sql::TableRef;
    block_on(async {
        server_made_keys(
            Engine::Postgres,
            TableRef::new("public", "jnana_made_keys"),
            "CREATE TABLE jnana_made_keys (id serial PRIMARY KEY, note text, amount numeric(10,2), made timestamp DEFAULT CURRENT_TIMESTAMP)",
            "DROP TABLE IF EXISTS jnana_made_keys",
        )
        .await;
        server_made_keys(
            Engine::MySql,
            TableRef::new("shop", "jnana_made_keys"),
            "CREATE TABLE jnana_made_keys (id int AUTO_INCREMENT PRIMARY KEY, note varchar(40), amount decimal(10,2), made timestamp DEFAULT CURRENT_TIMESTAMP)",
            "DROP TABLE IF EXISTS jnana_made_keys",
        )
        .await;
        if !oracle_up() {
            return;
        }
        server_made_keys(
            Engine::Oracle,
            TableRef::new("JNANA", "JNANA_MADE_KEYS"),
            "CREATE TABLE jnana_made_keys (id NUMBER GENERATED ALWAYS AS IDENTITY PRIMARY KEY, note VARCHAR2(40), amount NUMBER(10,2), made TIMESTAMP DEFAULT CURRENT_TIMESTAMP)",
            "DROP TABLE jnana_made_keys",
        )
        .await;
    });
}

/// A read that calls nothing that could write goes alone (PostgreSQL) or
/// with only its ROLLBACK (MySQL): no transaction is left open and a later
/// read sees others' commits. Any other read keeps the read-only wrapper.
#[test]
fn live_a_bare_read_opens_no_transaction() {
    if !enabled() {
        return;
    }
    block_on(async {
        for engine in [Engine::Postgres, Engine::MySql] {
            let admin = step("connect", Connection::open(profile(engine), ActivityLog::default())).await.expect("connect");
            scratch(&admin, engine, "jnana_tr").await;
            let log = ActivityLog::default();
            let conn = step("connect", Connection::open(profile(engine), log.clone())).await.expect("connect");
            let sql = "SELECT COUNT(*), MAX(v) FROM jnana_tr";
            let sent = |after: u64| log.since(after).into_iter().map(|e| e.sql).collect::<Vec<_>>();

            let before = log.last_seq();
            assert_eq!(count(&conn, sql).await, "2");
            let went = sent(before);
            assert!(!went.iter().any(|s| s.starts_with("BEGIN") || s.starts_with("START")), "{went:?}");
            assert_eq!(went.len(), if engine == Engine::Postgres { 1 } else { 2 }, "{went:?}");
            assert!(conn.snapshot().txn.is_none());

            // No snapshot is held: the next read sees what was committed since.
            apply(&admin, "INSERT INTO jnana_tr (id, v) VALUES (3, 3)").await;
            assert_eq!(count(&conn, sql).await, "3");

            // A function that isn't listed: wrapped in the read-only transaction.
            let before = log.last_seq();
            let unlisted = if engine == Engine::Postgres { "SELECT pg_sleep(0)" } else { "SELECT SLEEP(0)" };
            one(&conn, unlisted, 10).await;
            let went = sent(before);
            assert!(went.iter().any(|s| s.ends_with("READ ONLY")), "{went:?}");
            assert!(conn.snapshot().txn.is_none());

            // Inside an open transaction nothing is rolled back.
            one(&conn, "DELETE FROM jnana_tr WHERE id = 1", 0).await;
            let t = open_txn(&conn);
            assert_eq!(count(&conn, sql).await, "2");
            assert_eq!(open_txn(&conn), t);
            step("rollback", conn.rollback(t)).await.expect("rollback");

            step("close", conn.close()).await;
            apply(&admin, "DROP TABLE jnana_tr").await;
            step("close", admin.close()).await;
        }
    });
}

// ---------------------------------------------------------------------------
// Phase 3: staged connect, safety, transactions, keep-alive, pick database
// ---------------------------------------------------------------------------

use jnana_db::{ConnectErrorKind, Fix, Stage, StageState};

/// Connects with `p`, collecting the reported stages.
async fn staged(p: ConnectionProfile) -> (Result<Arc<Connection>, jnana_db::ConnectError>, Vec<(Stage, StageState)>) {
    let seen = Arc::new(parking_lot::Mutex::new(Vec::new()));
    let sink = seen.clone();
    let r = step("connect_staged", Connection::connect_staged(p, ActivityLog::default(), move |s, st| sink.lock().push((s, st)))).await;
    let seen = seen.lock().clone();
    (r, seen)
}

fn final_state<'a>(seen: &'a [(Stage, StageState)], pred: impl Fn(&Stage) -> bool) -> &'a StageState {
    &seen.iter().rev().find(|(s, _)| pred(s)).unwrap_or_else(|| panic!("stage not reported: {seen:?}")).1
}

#[test]
fn live_connect_staged() {
    if !enabled() {
        return;
    }
    block_on(async {
        for engine in [Engine::Postgres, Engine::MySql] {
            // Success: every stage reported, Open with the server version.
            let (r, seen) = staged(profile(engine)).await;
            let conn = r.unwrap_or_else(|e| panic!("{engine:?}: {e}"));
            assert!(matches!(final_state(&seen, |s| matches!(s, Stage::Reach { .. })), StageState::Done { .. }), "{seen:?}");
            assert!(matches!(final_state(&seen, |s| matches!(s, Stage::SignIn { .. })), StageState::Done { .. }));
            match final_state(&seen, |s| matches!(s, Stage::Open { .. })) {
                StageState::Done { detail, .. } => assert!(detail.contains(&conn.info.version), "{detail}"),
                other => panic!("{other:?}"),
            }
            assert!(conn.latency().is_some());
            assert_eq!(conn.status(), jnana_db::SessionStatus::Connected);

            // Pick database / schema.
            let dbs = step("list_databases", databases(&conn)).await.expect("databases");
            assert!(dbs.iter().any(|d| d.name == "shop" && d.current), "{dbs:?}");
            let schemas = step("list_schemas", schemas(&conn, "shop")).await.expect("schemas");
            assert!(schemas.iter().any(|s| s.tables > 0), "{schemas:?}");
            step("close", conn.close()).await;

            // Wrong password: SignIn fails, classified.
            let mut bad = profile(engine);
            bad.password = "wrong-password".into();
            let (r, seen) = staged(bad.clone()).await;
            let e = r.err().expect("must fail");
            assert_eq!(e.kind, ConnectErrorKind::AuthFailed, "{e:?}");
            assert!(matches!(final_state(&seen, |s| matches!(s, Stage::SignIn { .. })), StageState::Failed { .. }));
            assert!(!e.details(&bad).contains("wrong-password"));

            // Unknown database.
            let mut nodb = profile(engine);
            nodb.database = "no_such_db_jnana".into();
            let e = staged(nodb).await.0.err().expect("must fail");
            assert_eq!(e.kind, ConnectErrorKind::UnknownDatabase, "{e:?}");
            assert!(matches!(e.stage, Stage::Open { .. }));

            // Nothing on the port: PortClosed, with the real port suggested.
            let mut closed = profile(engine);
            closed.port = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
            closed.host = "127.0.0.1".into();
            let e = staged(closed).await.0.err().expect("must fail");
            assert!(matches!(e.kind, ConnectErrorKind::PortClosed { .. }), "{e:?}");
            assert_eq!(e.fix, Some(Fix::UsePort(engine.default_port())), "{e:?}");
        }
    });
}

#[test]
fn live_safety_and_session_setup() {
    if !enabled() {
        return;
    }
    block_on(async {
        for engine in [Engine::Postgres, Engine::MySql] {
            let mut p = profile(engine);
            p.name = "nfs-prod".into();
            p.read_only = true;
            p.statement_timeout = Some(Duration::from_secs(1));
            p.session_sql = match engine {
                Engine::Postgres => "SET application_name = 'jnana-live'".into(),
                _ => "SET @jnana_live = 42".into(),
            };
            let conn = step("connect", Connection::open(p, ActivityLog::default())).await.expect("connect");
            // The gate refuses writes before sending them (batch A: a
            // refusal, not a statement result).
            match gated(&conn, "UPDATE customers SET email = email WHERE 1 = 0").await {
                Gated::Refused(r) => {
                    assert_eq!(r.reason, RefuseReason::ReadOnly);
                    assert!(r.message.starts_with("nfs-prod is read-only."), "{}", r.message);
                }
                other => panic!("a write on a read-only connection: {other:?}"),
            }
            let r = one(&conn, "SELECT count(*) FROM customers", 10).await;
            rows(&r);
            // The session itself is read-only too.
            // MySQL 8 and MariaDB 11.1+ call it transaction_read_only, older
            // MariaDB tx_read_only; SHOW finds whichever exists.
            let (check, col) = match engine {
                Engine::Postgres => ("SHOW default_transaction_read_only", 0),
                _ => ("SHOW SESSION VARIABLES WHERE Variable_name IN ('tx_read_only', 'transaction_read_only')", 1),
            };
            let r = one(&conn, check, 10).await;
            assert!(matches!(rows(&r).cell(0, col), Some("on" | "ON" | "1")), "{r:?}");
            // Session SQL ran.
            let r = match engine {
                Engine::Postgres => one(&conn, "SHOW application_name", 10).await,
                _ => one(&conn, "SELECT @jnana_live", 10).await,
            };
            assert!(matches!(rows(&r).cell(0, 0), Some("jnana-live" | "42")), "{r:?}");
            // Statement timeout.
            let sleep = match engine {
                Engine::Postgres => "SELECT pg_sleep(3)",
                _ => "SELECT SLEEP(3) FROM customers LIMIT 1",
            };
            let started = Instant::now();
            let r = one(&conn, sleep, 10).await;
            assert!(started.elapsed() < Duration::from_millis(2800), "timeout applied: {r:?} after {:?}", started.elapsed());
            step("close", conn.close()).await;
        }
    });
}

/// The session's events for a run, a commit and an automatic rollback, on
/// a production connection (confirm commits, auto-rollback after 2 s).
async fn session_events(engine: Engine) {
    let setup = profile(engine);
    let admin = step("connect", Connection::open(setup, ActivityLog::default())).await.expect("connect");
    let (drop, ddl) = match engine {
        Engine::Postgres => ("DROP TABLE IF EXISTS jnana_tx_test", "CREATE TABLE jnana_tx_test (id int PRIMARY KEY, v int)"),
        Engine::MySql => ("DROP TABLE IF EXISTS jnana_tx_test", "CREATE TABLE jnana_tx_test (id int PRIMARY KEY, v int) ENGINE=InnoDB"),
        Engine::Oracle => ("DROP TABLE IF EXISTS jnana_tx_test", "CREATE TABLE jnana_tx_test (id NUMBER PRIMARY KEY, v NUMBER)"),
    };
    let _ = step("drop old", admin.run_script(drop, 0, RunRequest::you())).await;
    commit_open(&admin).await;
    apply(&admin, ddl).await;
    apply(&admin, "INSERT INTO jnana_tx_test (id, v) VALUES (1, 1)").await;
    apply(&admin, "INSERT INTO jnana_tx_test (id, v) VALUES (2, 2)").await;

    let mut p = profile(engine);
    p.environment = Some(jnana_db::Environment::Production);
    p.auto_rollback = Some(Duration::from_secs(2));
    p.keep_alive = None;
    let log = ActivityLog::default();
    let conn = step("connect", Connection::open(p, log.clone())).await.expect("connect");
    let mut events = conn.s1_events();
    let first = drain(&mut events);
    assert!(matches!(first.as_slice(), [SessionEvent::State(s)] if s.link == Link::Connected && s.txn.is_none()), "{first:?}");

    // A read: running, then not; logged; no transaction. It calls nothing,
    // so it goes alone; MySQL's closing ROLLBACK follows it.
    let before = log.last_seq();
    one(&conn, "SELECT * FROM jnana_tx_test", 10).await;
    let seen = drain(&mut events);
    let statements = if engine == Engine::MySql { 2 } else { 1 };
    let appended: Vec<SessionEvent> = (1..=statements).map(|i| SessionEvent::LogAppended { seq: before + i }).collect();
    assert_eq!(typed(&seen), appended, "{seen:?}");
    let running: Vec<bool> = states(&seen).iter().map(|s| s.running.is_some()).collect();
    assert_eq!(running, [true, false].repeat(statements as usize), "{seen:?}");
    assert!(states(&seen).windows(2).all(|w| w[1].rev == w[0].rev + 1));
    assert!(!conn.in_transaction());

    // A run with writes waits for Commit: Jnana's BEGIN (Oracle: the first
    // DML) opens the transaction, every statement is logged.
    let r = script(&conn, "UPDATE jnana_tx_test SET v = 10 WHERE id = 1; UPDATE jnana_tx_test SET v = 20", 10).await;
    assert!(r.iter().all(|r| !matches!(r.outcome, Outcome::Error(_))), "{r:?}");
    // The confirmed unbounded UPDATE's audit line comes first.
    let seen: Vec<SessionEvent> = typed(&drain(&mut events)).into_iter().skip(1).collect();
    let txn = conn.snapshot().txn.expect("pending commit");
    let logged = if engine == Engine::Oracle { 2 } else { 3 };
    assert_eq!(seen[0], SessionEvent::TxnOpened(txn.id), "{seen:?}");
    assert_eq!(seen.len(), 1 + logged, "{seen:?}");
    assert!(seen[1..].iter().all(|e| matches!(e, SessionEvent::LogAppended { .. })), "{seen:?}");
    let origin = if engine == Engine::Oracle { TxnOrigin::Implicit } else { TxnOrigin::Confirming };
    assert_eq!(txn.opened_by, origin);
    assert_eq!((txn.writes.len(), txn.rows_changed), (2, 3), "{txn:?}");
    assert!(txn.deadline.is_some_and(|d| d > Instant::now() && d <= Instant::now() + Duration::from_secs(2)));
    assert!(conn.auto_rollback_in().is_some_and(|d| d <= Duration::from_secs(2)));
    // Not visible elsewhere yet.
    let r = one(&admin, "SELECT v FROM jnana_tx_test WHERE id = 1", 10).await;
    assert_eq!(rows(&r).cell(0, 0), Some("1"));

    // Commit by id: committed, logged; the id is spent.
    step("commit", conn.commit(txn.id)).await.expect("commit");
    let seen = typed(&drain(&mut events));
    assert!(matches!(seen.as_slice(), [SessionEvent::TxnCommitted(id), SessionEvent::LogAppended { .. }] if *id == txn.id), "{seen:?}");
    assert_eq!(step("commit again", conn.commit(txn.id)).await, Err(TxnError::Gone));
    assert!(drain(&mut events).is_empty(), "nothing sent");
    let r = one(&admin, "SELECT v FROM jnana_tx_test WHERE id = 1", 10).await;
    assert_eq!(rows(&r).cell(0, 0), Some("20"));

    // Left alone, it rolls back by itself, once.
    one(&conn, "UPDATE jnana_tx_test SET v = 99", 10).await;
    let auto_from = log.last_seq();
    let second = open_txn(&conn);
    assert_ne!(second, txn.id);
    let seen = wait_for(&mut events, "auto-rollback", |e| matches!(e, SessionEvent::TxnRolledBack { .. })).await;
    assert_eq!(
        typed(&seen).last(),
        Some(&SessionEvent::TxnRolledBack { txn: second, cause: RollbackCause::Timeout, statements: 1, rows_changed: 2 })
    );
    tokio::time::sleep(Duration::from_millis(1500)).await;
    let later = typed(&drain(&mut events));
    assert!(later.iter().all(|e| matches!(e, SessionEvent::LogAppended { .. })), "{later:?}");
    assert!(!conn.in_transaction());
    assert_eq!(step("rollback", conn.rollback(second)).await, Err(TxnError::Gone));
    let rollbacks = log.since(auto_from).iter().filter(|e| e.sql == "ROLLBACK").count();
    assert_eq!(rollbacks, 1, "one automatic ROLLBACK");
    let r = one(&admin, "SELECT max(v) FROM jnana_tx_test", 10).await;
    assert_eq!(rows(&r).cell(0, 0), Some("20"));

    // DDL that commits by itself is asked about before anything is sent.
    let sent = log.last_seq();
    let asked = gated(&conn, "UPDATE jnana_tx_test SET v = 1 WHERE id = 1; ALTER TABLE jnana_tx_test ADD w int").await;
    let flagged = match asked {
        Gated::NeedsConfirmation(c) => c.reasons.iter().any(|r| matches!(r, Reason::ImplicitCommit { .. })),
        Gated::Ran(_) => false,
        Gated::Refused(r) => panic!("{r}"),
    };
    assert_eq!(flagged, engine != Engine::Postgres);
    if flagged {
        assert_eq!(log.last_seq(), sent, "asking sends and logs nothing");
    } else {
        // PostgreSQL ran it, in Jnana's transaction: roll it back.
        step("rollback ddl", conn.rollback(open_txn(&conn))).await.expect("rollback");
    }

    // The user's DDL is announced.
    let mut admin_events = admin.s1_events();
    apply(&admin, "DROP TABLE jnana_tx_test").await;
    let seen = typed(&drain(&mut admin_events));
    assert!(seen.contains(&SessionEvent::DdlExecuted { statement: "DROP TABLE jnana_tx_test".into() }), "{seen:?}");
    step("close", conn.close()).await;
    assert!(matches!(drain(&mut events).last(), Some(SessionEvent::State(s)) if s.link == Link::Closed));
    assert_eq!(step("stream ends", events.recv()).await, None);
    step("close", admin.close()).await;
}

#[test]
fn live_session_events() {
    if !enabled() {
        return;
    }
    block_on(async {
        session_events(Engine::Postgres).await;
        session_events(Engine::MySql).await;
    });
}

#[test]
fn live_oracle_session_events() {
    if !enabled() || !oracle_up() {
        return;
    }
    block_on(session_events(Engine::Oracle));
}

#[test]
fn live_keep_alive_marks_lost() {
    if !enabled() {
        return;
    }
    block_on(async {
        let mut p = profile(Engine::Postgres);
        p.keep_alive = Some(Duration::from_secs(1));
        let conn = step("connect", Connection::open(p, ActivityLog::default())).await.expect("connect");
        let killer = step("connect", Connection::open(profile(Engine::Postgres), ActivityLog::default())).await.expect("connect");
        assert!(step("ping", conn.s1().ping()).await.is_some());
        let sid = conn.server_info().session_id;
        let mut events = conn.s1_events();
        one(&killer, &format!("SELECT pg_terminate_backend({sid})"), 10).await;
        wait_for(&mut events, "keep-alive notices", |e| matches!(e, SessionEvent::State(s) if s.link == Link::Lost)).await;
        // Phase 5a: no tab held it, so the lost connection is closed and
        // replaced quietly (one always stays open); nothing says "did not run".
        until("replaced", || conn.pool().open() == 1 && conn.sessions().iter().all(|s| s.server_info().session_id != sid)).await;
        let tab = Tab::new(&conn, 1);
        let r = tab.one("SELECT 1").await;
        assert_eq!(rows(&r).cell(0, 0), Some("1"), "{r:?}");
        step("close", conn.close()).await;
        step("close", killer.close()).await;
    });
}

#[test]
fn live_oracle_staged() {
    if !enabled() || !oracle_up() {
        return;
    }
    block_on(async {
        let (r, _) = staged(profile(Engine::Oracle)).await;
        let conn = r.expect("connect");
        let schemas = step("list_schemas", schemas(&conn, "")).await.expect("schemas");
        assert!(schemas.iter().any(|s| s.name == "JNANA"), "{schemas:?}");
        step("close", conn.close()).await;
        let mut bad = profile(Engine::Oracle);
        bad.password = "nope".into();
        assert_eq!(staged(bad).await.0.err().unwrap().kind, ConnectErrorKind::AuthFailed);
        let mut svc = profile(Engine::Oracle);
        svc.database = "NOSUCHSVC".into();
        assert_eq!(staged(svc).await.0.err().unwrap().kind, ConnectErrorKind::UnknownDatabase);
    });
}

// ---------------------------------------------------------------------------
// Batch A (phase 4): server-side safety, the gate, loss and epochs
// ---------------------------------------------------------------------------

/// A fresh scratch table `name` with rows 1 and 2, created by `admin`.
async fn scratch(admin: &Connection, engine: Engine, name: &str) {
    let _ = step("drop old", admin.run_script(&format!("DROP TABLE IF EXISTS {name}"), 0, RunRequest::you())).await;
    let ddl = match engine {
        Engine::Oracle => format!("CREATE TABLE {name} (id NUMBER PRIMARY KEY, v NUMBER)"),
        _ => format!("CREATE TABLE {name} (id int PRIMARY KEY, v int)"),
    };
    one(admin, &ddl, 0).await;
    one(admin, &format!("INSERT INTO {name} (id, v) VALUES (1, 1)"), 0).await;
    one(admin, &format!("INSERT INTO {name} (id, v) VALUES (2, 2)"), 0).await;
    if let Some(t) = admin.snapshot().txn {
        step("commit seed", admin.commit(t.id)).await.expect("commit seed");
    }
}

async fn count(conn: &Connection, sql: &str) -> String {
    let r = one(conn, sql, 10).await;
    rows(&r).cell(0, 0).unwrap_or_default().to_string()
}

/// Whether the Oracle test user may run ALTER SYSTEM (cancel or kill
/// another session). A local user often may not: the tests that need it
/// skip that part and say so.
async fn oracle_alter_system(conn: &Connection) -> bool {
    count(conn, "SELECT COUNT(*) FROM session_privs WHERE privilege = 'ALTER SYSTEM'").await != "0"
}

/// A connect that must fail at Open, naming `statement`.
async fn connect_fails_naming(p: ConnectionProfile, statement: &str) {
    let e = step("connect", Connection::open(p, ActivityLog::default())).await.err().expect("connect must fail");
    let e = jnana_db::ConnectError::from_anyhow(&e).expect("a ConnectError").clone();
    assert!(matches!(e.stage, jnana_db::Stage::Open { .. }), "{e:?}");
    assert_eq!(e.title, "The session setup failed.");
    assert!(e.message.contains(statement), "{e:?}");
}

#[test]
fn live_postgres_read_only_on_the_server() {
    if !enabled() {
        return;
    }
    block_on(async {
        let admin = step("connect", Connection::open(profile(Engine::Postgres), ActivityLog::default())).await.expect("connect");
        scratch(&admin, Engine::Postgres, "jnana_ro").await;
        apply(&admin, "CREATE OR REPLACE FUNCTION jnana_ro_f() RETURNS int LANGUAGE sql AS 'INSERT INTO jnana_ro VALUES (9, 9) RETURNING 1'").await;
        let mut p = profile(Engine::Postgres);
        p.read_only = true;
        let log = ActivityLog::default();
        let conn = step("connect", Connection::open(p.clone(), log.clone())).await.expect("connect");
        assert_eq!(count(&conn, "SHOW default_transaction_read_only").await, "on");
        // A typed INSERT is refused with nothing sent: Activity shows only the refusal.
        let before = log.last_seq();
        assert_eq!(refusal(gated(&conn, "INSERT INTO jnana_ro VALUES (3, 3)").await), RefuseReason::ReadOnly);
        let after = log.since(before);
        assert!(matches!(after.as_slice(), [e] if e.origin == Origin::User && e.status.is_err()), "{after:?}");
        // A function that writes, behind a SELECT, fails on the server.
        let r = one(&conn, "SELECT jnana_ro_f()", 10).await;
        assert!(error(&r).contains("read-only transaction"), "{r:?}");
        // Still read-only after a reconnect.
        step("reconnect", conn.reconnect()).await.expect("reconnect");
        assert_eq!(count(&conn, "SHOW default_transaction_read_only").await, "on");
        // Session SQL that turns it off fails the connect at Open, naming it.
        p.session_sql = "SET SESSION CHARACTERISTICS AS TRANSACTION READ WRITE".into();
        connect_fails_naming(p, "SET SESSION CHARACTERISTICS AS TRANSACTION READ WRITE").await;
        step("close", conn.close()).await;
        apply(&admin, "DROP FUNCTION jnana_ro_f()").await;
        apply(&admin, "DROP TABLE jnana_ro").await;
        step("close", admin.close()).await;
    });
}

#[test]
fn live_postgres_confirm_commits() {
    if !enabled() {
        return;
    }
    block_on(async {
        let admin = step("connect", Connection::open(profile(Engine::Postgres), ActivityLog::default())).await.expect("connect");
        scratch(&admin, Engine::Postgres, "jnana_cc").await;
        apply(&admin, "CREATE OR REPLACE FUNCTION jnana_cc_f() RETURNS int LANGUAGE sql AS 'INSERT INTO jnana_cc VALUES (9, 9) RETURNING 1'").await;
        let mut p = profile(Engine::Postgres);
        p.confirm_commits = true;
        let conn = step("connect", Connection::open(p, ActivityLog::default())).await.expect("connect");
        let mut events = conn.s1_events();
        drain(&mut events);
        // A SELECT leaves no transaction open, on the server either.
        let pid = conn.server_info().session_id;
        one(&conn, "SELECT * FROM jnana_cc", 10).await;
        assert!(conn.snapshot().txn.is_none());
        assert!(!typed(&drain(&mut events)).iter().any(|e| matches!(e, SessionEvent::TxnOpened(_))));
        assert_eq!(count(&admin, &format!("SELECT state FROM pg_stat_activity WHERE pid = {pid}")).await, "idle");
        // A writing function behind SELECT fails; nothing changed.
        let r = one(&conn, "SELECT jnana_cc_f()", 10).await;
        assert!(error(&r).contains("read-only transaction"), "{r:?}");
        assert!(error(&r).contains(jnana_db::gate::READ_ONLY_READ_HINT), "{r:?}");
        assert_eq!(count(&admin, "SELECT count(*) FROM jnana_cc").await, "2");
        // A CTE that deletes opens Jnana's transaction; others still see the row.
        one(&conn, "WITH d AS (DELETE FROM jnana_cc WHERE id = 1 RETURNING *) SELECT * FROM d", 10).await;
        let t = conn.snapshot().txn.expect("open");
        assert_eq!(t.opened_by, TxnOrigin::Confirming);
        assert_eq!(count(&admin, "SELECT count(*) FROM jnana_cc").await, "2");
        step("rollback", conn.rollback(t.id)).await.expect("rollback");
        assert_eq!(count(&conn, "SELECT count(*) FROM jnana_cc").await, "2");
        // Issue #111: an UPDATE that matches no row. Jnana's BEGIN is open on
        // the server with no transaction id yet; the transaction stays open
        // here too, counted, until Commit.
        let r = one(&conn, "UPDATE jnana_cc SET v = v WHERE id = -1", 10).await;
        assert_eq!(affected(&r), 0);
        let t = conn.snapshot().txn.expect("the BEGIN is still open after a 0-row UPDATE");
        assert_eq!(t.opened_by, TxnOrigin::Confirming);
        assert_eq!((t.writes.len(), t.rows_changed), (1, 0));
        assert!(!typed(&drain(&mut events)).iter().any(|e| matches!(e, SessionEvent::TxnCommitted(_))));
        assert_eq!(count(&admin, &format!("SELECT state FROM pg_stat_activity WHERE pid = {pid}")).await, "idle in transaction");
        // A read in it keeps it open as well.
        one(&conn, "SELECT * FROM jnana_cc", 10).await;
        assert_eq!(open_txn(&conn), t.id);
        step("commit", conn.commit(t.id)).await.expect("commit");
        assert!(conn.snapshot().txn.is_none());
        assert_eq!(count(&admin, &format!("SELECT state FROM pg_stat_activity WHERE pid = {pid}")).await, "idle");
        // The user's own BEGIN followed only by reads stays open.
        one(&conn, "BEGIN", 10).await;
        let t = open_txn(&conn);
        one(&conn, "SELECT * FROM jnana_cc", 10).await;
        assert_eq!(open_txn(&conn), t);
        step("rollback", conn.rollback(t)).await.expect("rollback");
        // What can't run in a transaction is asked about, then runs as it is.
        for sql in ["VACUUM jnana_cc", "CREATE INDEX CONCURRENTLY jnana_cc_v ON jnana_cc (v)"] {
            let c = match gated(&conn, sql).await {
                Gated::NeedsConfirmation(c) => c,
                other => panic!("{sql}: {other:?}"),
            };
            assert!(matches!(c.reasons.as_slice(), [Reason::ImplicitCommit { .. }]), "{sql}: {:?}", c.reasons);
            let ran = step(sql, conn.run_script(sql, 10, RunRequest::with_token(Some(c.token)))).await.ran().expect("confirmed");
            assert!(!matches!(ran[0].outcome, Outcome::Error(_)), "{sql}: {ran:?}");
            assert!(conn.snapshot().txn.is_none(), "{sql}");
        }
        // Inside a transaction it is refused.
        one(&conn, "BEGIN", 10).await;
        assert!(matches!(refusal(gated(&conn, "VACUUM jnana_cc").await), RefuseReason::OutsideTransaction { .. }));
        step("rollback", conn.rollback(open_txn(&conn))).await.expect("rollback");
        step("close", conn.close()).await;
        apply(&admin, "DROP FUNCTION jnana_cc_f()").await;
        apply(&admin, "DROP TABLE jnana_cc").await;
        step("close", admin.close()).await;
    });
}

fn mysql_read_only_var(conn: &Connection) -> &'static str {
    let v = conn.server_info().version;
    let old_maria = v.starts_with("MariaDB 10.") || v.starts_with("MariaDB 11.0");
    if old_maria { "SELECT @@session.tx_read_only" } else { "SELECT @@session.transaction_read_only" }
}

#[test]
fn live_mysql_read_only_and_confirm_commits() {
    if !enabled() {
        return;
    }
    block_on(async {
        let admin = step("connect", Connection::open(profile(Engine::MySql), ActivityLog::default())).await.expect("connect");
        scratch(&admin, Engine::MySql, "jnana_my").await;
        let _ = step("drop f", admin.run_script("DROP FUNCTION IF EXISTS jnana_my_f", 0, RunRequest::you())).await;
        let made = apply(&admin, "CREATE FUNCTION jnana_my_f() RETURNS int MODIFIES SQL DATA BEGIN INSERT INTO jnana_my VALUES (9, 9); RETURN 1; END").await;
        // With binary logging on (MySQL's default), a function that writes
        // may only be created by SUPER or where the server trusts creators.
        let function = !matches!(&made.outcome, Outcome::Error(e) if e.contains("1419"));
        if function {
            assert!(!matches!(made.outcome, Outcome::Error(_)), "{made:?}");
        } else {
            eprintln!("skipped the writing function: this server needs log_bin_trust_function_creators = 1 (or SUPER) to create one.");
        }

        // Read-only.
        let mut p = profile(Engine::MySql);
        p.read_only = true;
        let conn = step("connect", Connection::open(p, ActivityLog::default())).await.expect("connect");
        let var = mysql_read_only_var(&conn);
        assert_eq!(count(&conn, var).await, "1");
        if function {
            let r = one(&conn, "SELECT jnana_my_f()", 10).await;
            assert!(error(&r).contains("1792"), "{r:?}");
        }
        assert_eq!(refusal(gated(&conn, "/*!50000 DELETE FROM jnana_my */").await), RefuseReason::ReadOnly);
        step("reconnect", conn.reconnect()).await.expect("reconnect");
        assert_eq!(count(&conn, var).await, "1");
        step("close", conn.close()).await;

        // Confirm commits: autocommit off; a DELETE waits for Commit.
        let mut p = profile(Engine::MySql);
        p.confirm_commits = true;
        let conn = step("connect", Connection::open(p, ActivityLog::default())).await.expect("connect");
        assert_eq!(count(&conn, "SELECT @@autocommit").await, "0");
        one(&conn, "DELETE FROM jnana_my WHERE id = 1", 10).await;
        let t = conn.snapshot().txn.expect("open");
        assert_eq!(count(&admin, "SELECT count(*) FROM jnana_my").await, "2");
        step("commit", conn.commit(t.id)).await.expect("commit");
        assert_eq!(count(&admin, "SELECT count(*) FROM jnana_my").await, "1");
        assert_eq!(refusal(gated(&conn, "SET autocommit = 1").await), RefuseReason::AutocommitSwitch);
        match gated(&conn, "ALTER TABLE jnana_my ADD w int").await {
            Gated::NeedsConfirmation(c) => assert!(matches!(c.reasons.as_slice(), [Reason::ImplicitCommit { .. }])),
            other => panic!("{other:?}"),
        }
        step("close", conn.close()).await;
        if function {
            apply(&admin, "DROP FUNCTION jnana_my_f").await;
        }
        apply(&admin, "DROP TABLE jnana_my").await;
        step("close", admin.close()).await;
    });
}

/// Statements that commit by themselves and then fail, each after an UPDATE
/// in an open transaction: what Jnana shows of the transaction is what the
/// server holds. A syntax error commits nothing.
#[test]
fn live_mysql_a_failed_statement_that_commits_is_told() {
    if !enabled() {
        return;
    }
    const FAILING: &[&str] = &[
        "ALTER TABLE jnana_fc ADD v int",
        "ALTER TABLE jnana_fc_none ADD w int",
        "ALTER TABLE jnana_fc DROP COLUMN none",
        "ALTER TABLE jnana_fc ADD UNIQUE KEY (same)",
        "CREATE TABLE jnana_fc (id int)",
        "CREATE TABLE jnana_fc_x (id int, id int)",
        "CREATE INDEX i ON jnana_fc (none)",
        "CREATE VIEW jnana_fc AS SELECT 1",
        "DROP TABLE jnana_fc_none",
        "DROP INDEX none ON jnana_fc",
        "DROP VIEW jnana_fc_none",
        "DROP PROCEDURE jnana_fc_none",
        "DROP TRIGGER jnana_fc_none",
        "TRUNCATE TABLE jnana_fc_none",
        "RENAME TABLE jnana_fc_none TO jnana_fc_other",
        "GRANT SELECT ON jnana_fc_none TO CURRENT_USER",
        "LOCK TABLES jnana_fc_none READ",
        "CREATE TRIGGER jnana_fc_t BEFORE INSERT ON jnana_fc_none FOR EACH ROW SET @a = 1",
        "ANALYZE TABLE jnana_fc_none, jnana_fc_none",
        "ALTER VIEW jnana_fc_none AS SELECT 1",
        "ALTER TABLE jnana_fc ENGINE = none_such",
    ];
    block_on(async {
        let admin = step("connect", Connection::open(profile(Engine::MySql), ActivityLog::default())).await.expect("connect");
        let mut p = profile(Engine::MySql);
        p.confirm_commits = true;
        let conn = step("connect", Connection::open(p, ActivityLog::default())).await.expect("connect");
        let mut wrong = Vec::new();
        for statement in FAILING.iter().copied().chain(["ALTER TABLE jnana_fc ADD ,,,"]) {
            apply(&admin, "DROP TABLE IF EXISTS jnana_fc").await;
            apply(&admin, "CREATE TABLE jnana_fc (id int PRIMARY KEY, v int, same int)").await;
            apply(&admin, "INSERT INTO jnana_fc VALUES (1, 1, 7), (2, 2, 7)").await;
            one(&conn, "UPDATE jnana_fc SET v = 100 WHERE id = 1", 10).await;
            assert!(conn.snapshot().txn.is_some(), "{statement}");
            let gated = step(statement, conn.run_script(statement, 10, RunRequest::you())).await;
            let results = match gated {
                Gated::Ran(results) => results,
                Gated::NeedsConfirmation(c) => step(statement, conn.run_script(statement, 10, RunRequest::with_token(Some(c.token)))).await.ran().expect("ran"),
                Gated::Refused(r) => panic!("{statement}: {r}"),
            };
            let saved = count(&admin, "SELECT v FROM jnana_fc WHERE id = 1").await == "100";
            let open = conn.snapshot().txn.map(|t| t.id);
            // The server ignores a statement that only warns.
            let failed = matches!(results[0].outcome, Outcome::Error(_));
            if saved && open.is_some() {
                wrong.push(format!("{statement}: committed, still shown open ({:?})", results[0].outcome));
            }
            if !saved && open.is_none() {
                wrong.push(format!("{statement}: not saved, shown ended ({:?})", results[0].outcome));
            }
            if failed && saved && !error(&results[0]).contains("The earlier changes were committed when this statement began") {
                wrong.push(format!("{statement}: {}", error(&results[0])));
            }
            if let Some(t) = open {
                step("rollback", conn.rollback(t)).await.expect("rollback");
            }
        }
        step("close", conn.close()).await;
        apply(&admin, "DROP TABLE IF EXISTS jnana_fc").await;
        step("close", admin.close()).await;
        assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    });
}

/// Live 9 Dec: `SELECT note::varchar2(10) FROM …` on Oracle ran for 120 s
/// until stopped: `:varchar2` was taken for a bind with no value, and the
/// server waited for it. Neither a `::` cast nor a typed `:name` with no
/// value may wait: Oracle's own error, or Jnana's refusal naming the bind,
/// at once.
#[test]
fn live_oracle_unbound_binds_fail_fast() {
    if !enabled() || !oracle_up() {
        return;
    }
    block_on(async {
        let conn = step("connect", Connection::open(profile(Engine::Oracle), ActivityLog::default())).await.expect("connect");
        let fast = |started: std::time::Instant, what: &str| {
            assert!(started.elapsed() < std::time::Duration::from_secs(5), "{what}: took {:?}", started.elapsed());
        };
        // A PostgreSQL-style cast: no bind; Oracle says what is wrong.
        let started = std::time::Instant::now();
        let r = one(&conn, "SELECT dummy::varchar2(10) FROM dual", 10).await;
        fast(started, "the :: cast");
        let e = error(&r);
        assert!(e.starts_with("ORA-") && !e.contains("ORA-01008") && !e.contains("ORA-01013"), "{e}");
        // A real bind with no value: refused before it is sent.
        let started = std::time::Instant::now();
        let r = one(&conn, "SELECT :name FROM dual", 10).await;
        fast(started, "an unbound :name");
        assert_eq!(error(&r), ":NAME has no value; nothing was sent.", "{r:?}");
        let r = one(&conn, "UPDATE jnana_nothing SET a = :a WHERE 1 = 0", 10).await;
        assert!(error(&r).contains(":A has no value"), "{r:?}");
        // The session is fine afterwards; sent as typed: no `sent`.
        let r = one(&conn, "SELECT 1 FROM dual", 10).await;
        assert!(matches!(r.outcome, Outcome::Rows(_)), "{r:?}");
        assert_eq!(r.sent, None);
        // A rewrite says what was sent: LIMIT as FETCH FIRST.
        let r = one(&conn, "SELECT dummy FROM dual LIMIT 1", 10).await;
        assert!(matches!(r.outcome, Outcome::Rows(_)), "{r:?}");
        let sent = r.sent.as_deref().unwrap_or_else(|| panic!("the rewrite: {r:?}"));
        assert!(sent.contains("FETCH FIRST 1 ROWS ONLY") && !sent.contains("LIMIT"), "{sent}");
        // A PL/SQL assignment is no bind.
        let r = one(&conn, "DECLARE n NUMBER; BEGIN n := 1; END;", 10).await;
        assert!(!matches!(r.outcome, Outcome::Error(_)), "{r:?}");
        if let Some(t) = conn.snapshot().txn {
            step("rollback", conn.rollback(t.id)).await.expect("rollback");
        }
        step("close", conn.close()).await;
    });
}

#[test]
fn live_oracle_safety() {
    if !enabled() || !oracle_up() {
        return;
    }
    block_on(async {
        let admin = step("connect", Connection::open(profile(Engine::Oracle), ActivityLog::default())).await.expect("connect");
        scratch(&admin, Engine::Oracle, "jnana_ora").await;
        // Read-only refuses DML and a PL/SQL block.
        let mut p = profile(Engine::Oracle);
        p.read_only = true;
        let conn = step("connect", Connection::open(p, ActivityLog::default())).await.expect("connect");
        assert_eq!(refusal(gated(&conn, "UPDATE jnana_ora SET v = 0 WHERE id = 1").await), RefuseReason::ReadOnly);
        assert_eq!(refusal(gated(&conn, "BEGIN UPDATE jnana_ora SET v = 0; END;").await), RefuseReason::ReadOnly);
        step("close", conn.close()).await;
        // Confirm commits: a block that updates opens an implicit transaction.
        let mut p = profile(Engine::Oracle);
        p.confirm_commits = true;
        let conn = step("connect", Connection::open(p, ActivityLog::default())).await.expect("connect");
        one(&conn, "BEGIN UPDATE jnana_ora SET v = 0 WHERE id = 1; END;", 10).await;
        let t = conn.snapshot().txn.expect("open");
        assert_eq!(t.opened_by, TxnOrigin::Implicit);
        assert_eq!(count(&admin, "SELECT v FROM jnana_ora WHERE id = 1").await, "1");
        step("rollback", conn.rollback(t.id)).await.expect("rollback");
        assert_eq!(count(&conn, "SELECT v FROM jnana_ora WHERE id = 1").await, "1");
        // Closing with an open transaction commits nothing.
        one(&conn, "UPDATE jnana_ora SET v = 7 WHERE id = 2", 10).await;
        step("close", conn.close()).await;
        assert_eq!(count(&admin, "SELECT v FROM jnana_ora WHERE id = 2").await, "2");
        apply(&admin, "DROP TABLE jnana_ora").await;
        step("close", admin.close()).await;
    });
}

/// Kills server session `id` (a pid, a MySQL thread, an Oracle "sid,serial").
async fn kill_session(engine: Engine, killer: &Connection, id: &str) {
    let sql = match engine {
        Engine::Postgres => format!("SELECT pg_terminate_backend({id})"),
        Engine::MySql => format!("KILL {id}"),
        Engine::Oracle => format!("ALTER SYSTEM KILL SESSION '{id}' IMMEDIATE"),
    };
    let r = apply(killer, &sql).await;
    assert_killed(engine, killer, id, &r).await;
}

/// Checks a kill statement's result. Oracle answers ORA-00031 "session
/// marked for kill" when the session can't end at once (it is in a call or
/// a network wait): the kill is pending, not refused, so this waits (within
/// [`STEP`]) until the session is gone from v$session.
async fn assert_killed(engine: Engine, killer: &Connection, id: &str, r: &StatementResult) {
    match &r.outcome {
        Outcome::Error(e) if engine == Engine::Oracle && e.contains("ORA-00031") => {
            let (sid, serial) = id.split_once(',').expect("an Oracle session id is sid,serial");
            let sql = format!("SELECT count(*) FROM v$session WHERE sid = {sid} AND serial# = {serial}");
            step("the session marked for kill ends", async {
                while count(killer, &sql).await != "0" {
                    tokio::time::sleep(Duration::from_millis(100)).await;
                }
            })
            .await;
        }
        Outcome::Error(_) => panic!("the kill failed: {r:?}"),
        _ => {}
    }
}

/// Waits (within [`STEP`]) until `done` holds: the pool settles on the
/// database runtime.
async fn until(what: &str, done: impl Fn() -> bool) {
    step(what, async {
        while !done() {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await;
}

/// A query tab as the app borrows (phase 5a): each run takes a query
/// connection from the pool (the one it holds, else a free one, else it
/// waits), and gives it back when the run ends unless a transaction or
/// session state pins it to the tab.
struct Tab<'a> {
    conn: &'a Connection,
    who: Borrower,
}

impl<'a> Tab<'a> {
    fn new(conn: &'a Connection, n: u64) -> Self {
        Tab { conn, who: Borrower(n) }
    }

    async fn lease(&self) -> Lease {
        step("acquire", self.conn.acquire(self.who)).await.expect("a connection")
    }

    async fn gated(&self, sql: &str, req: RunRequest) -> Gated<Vec<StatementResult>> {
        let lease = self.lease().await;
        // The run counts its own use: the lease goes back at once.
        let (handle, done) = lease.start_script(sql, 10, req);
        drop(lease);
        let r = step(sql, done).await.expect("the run ran");
        drop(handle);
        r
    }

    async fn one(&self, sql: &str) -> StatementResult {
        let r = match self.gated(sql, RunRequest::you()).await {
            Gated::Ran(r) => r,
            Gated::NeedsConfirmation(c) => self.gated(sql, RunRequest::with_token(Some(c.token))).await.ran().expect("confirmed"),
            Gated::Refused(r) => panic!("{sql}: refused: {r}"),
        };
        assert_eq!(r.len(), 1, "{sql}: {r:?}");
        r.into_iter().next().expect("one")
    }

    /// The connection the tab holds now (running on it, or pinned).
    fn held(&self) -> Option<PooledConn> {
        self.conn.pool().held_by(self.who).cloned()
    }
}

async fn loss(engine: Engine) {
    let log = ActivityLog::default();
    let admin = step("connect", Connection::open(profile(engine), log.clone())).await.expect("connect");
    if engine == Engine::Oracle && !oracle_alter_system(&admin).await {
        eprintln!("skipped: the Oracle test user has no ALTER SYSTEM, so no session can be killed (GRANT ALTER SYSTEM TO jnana to run this)");
        admin.close().await;
        return;
    }
    let table = "jnana_loss";
    scratch(&admin, engine, table).await;
    let ping = if engine == Engine::Postgres { "SELECT 1" } else { "SELECT 1 FROM DUAL" };
    let sleep = match engine {
        Engine::Postgres => "SELECT pg_sleep(5)",
        Engine::MySql => "SELECT SLEEP(5)",
        Engine::Oracle => "BEGIN DBMS_SESSION.SLEEP(5); END;",
    };

    // Killed while a tab's statement runs in autocommit: its outcome is
    // unknown. Nothing pinned the connection, so it closes and the tab's
    // next run gets a fresh one (phase 5a).
    let conn = step("connect", Connection::open(profile(engine), log.clone())).await.expect("connect");
    let a = Tab::new(&conn, 1);
    let lease = a.lease().await;
    let sid = lease.server_info().session_id;
    let mut events = lease.events();
    let (handle, done) = lease.start_script(sleep, 10, RunRequest::you());
    drop(lease);
    tokio::time::sleep(Duration::from_millis(1000)).await;
    kill_session(engine, &admin, &sid).await;
    let r = step("in flight", done).await.expect("ran").ran().expect("ran");
    drop(handle);
    assert!(matches!(r[0].outcome, Outcome::Unknown(_)), "{r:?}");
    let seen = typed(&drain(&mut events));
    assert!(
        seen.iter().any(|e| matches!(e, SessionEvent::SessionLost { in_flight: Some(InFlight::Unknown { .. }), .. })),
        "{seen:?}"
    );
    until("replaced", || conn.sessions().iter().all(|s| s.server_info().session_id != sid)).await;
    assert_eq!(rows(&a.one(ping).await).row_count(), 1, "a fresh connection");

    // Killed with a transaction of 2 writes after a SET: the SET pins the
    // connection to its tab, so it reconnects in place with a new epoch;
    // Commit of the old one says Lost. The SET is not restored.
    let set = match engine {
        Engine::Postgres => "SET application_name = 'jnana_loss'",
        Engine::MySql => "SET @jnana_loss = 1",
        Engine::Oracle => "ALTER SESSION SET NLS_DATE_FORMAT = 'YYYY'",
    };
    let b = Tab::new(&conn, 2);
    b.one(set).await;
    let held = b.held().expect("the SET pins it");
    assert!(matches!(held.pin, Some(Pin::State(_))), "{held:?}");
    let s = conn.session(held.session).expect("open");
    let epoch = s.snapshot().epoch;
    if engine != Engine::Oracle {
        b.one("BEGIN").await;
    }
    b.one(&format!("UPDATE {table} SET v = 5 WHERE id = 1")).await;
    b.one(&format!("UPDATE {table} SET v = 6 WHERE id = 2")).await;
    assert_eq!(b.held().map(|c| c.session), Some(held.session), "B keeps its connection");
    let txn = s.snapshot().txn.expect("open").id;
    let mut events = s.events();
    kill_session(engine, &admin, &s.server_info().session_id).await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    let r = b.one(ping).await;
    assert!(matches!(r.outcome, Outcome::Unknown(_)), "{r:?}");
    let seen = typed(&drain(&mut events));
    assert!(
        seen.iter().any(|e| matches!(e, SessionEvent::SessionLost { txn: Some(t), .. } if t.id == txn && t.statements == 2)),
        "{seen:?}"
    );
    let now = s.snapshot();
    assert_eq!(now.epoch.get(), epoch.get() + 1);
    assert_eq!(now.not_restored, [set]);
    assert!(matches!(step("commit old", s.commit(txn)).await, Err(TxnError::Lost { txn: t, epoch: e }) if t == txn && e == epoch));
    // Replay restores the setting.
    let replayed = step("replay", s.replay_settings(now.epoch, RunRequest::you())).await.ran().expect("ran");
    assert!(replayed.iter().all(|r| !matches!(r.outcome, Outcome::Error(_))), "{replayed:?}");
    assert!(s.snapshot().not_restored.is_empty());
    if engine == Engine::Postgres {
        // B's last connection, by affinity.
        assert_eq!(rows(&b.one("SHOW application_name").await).cell(0, 0), Some("jnana_loss"));
    }
    step("close", conn.close()).await;

    // A manual profile: a pinned connection stays lost, with its tab,
    // until Reconnect.
    let mut p = profile(engine);
    p.reconnect = ReconnectMode::Manual;
    let conn = step("connect", Connection::open(p, log.clone())).await.expect("connect");
    let c = Tab::new(&conn, 3);
    c.one(set).await;
    let held = c.held().expect("the SET pins it");
    let s = conn.session(held.session).expect("open");
    kill_session(engine, &admin, &s.server_info().session_id).await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    let r = c.one(ping).await;
    assert!(matches!(r.outcome, Outcome::Unknown(_)), "{r:?}");
    assert_eq!(s.snapshot().link, Link::Lost, "no reconnect by itself");
    assert_eq!(c.held().map(|x| x.session), Some(held.session), "still the tab's");
    assert_eq!(refusal(c.gated(ping, RunRequest::you()).await), RefuseReason::SessionLost);
    step("reconnect", conn.reconnect_lost()).await.expect("reconnect");
    assert_eq!(s.snapshot().link, Link::Connected);
    step("close", conn.close()).await;
    apply(&admin, &format!("DROP TABLE {table}")).await;
    step("close", admin.close()).await;
}

#[test]
fn live_loss_and_epochs() {
    if !enabled() {
        return;
    }
    block_on(async {
        loss(Engine::Postgres).await;
        loss(Engine::MySql).await;
    });
}

/// Needs ALTER SYSTEM for the kill; run as a user that has it.
#[test]
fn live_oracle_loss_and_epochs() {
    if !enabled() || !oracle_up() {
        return;
    }
    block_on(loss(Engine::Oracle));
}

// ---------------------------------------------------------------------------
// Batch B: control lane, owned runs, metadata scheduling, sessions per tab
// ---------------------------------------------------------------------------

fn sleep_sql(engine: Engine, secs: u32) -> String {
    match engine {
        Engine::Postgres => format!("SELECT pg_sleep({secs})"),
        Engine::MySql => format!("SELECT SLEEP({secs})"),
        Engine::Oracle => format!("BEGIN DBMS_SESSION.SLEEP({secs}); END;"),
    }
}

fn ping_sql(engine: Engine) -> &'static str {
    if engine == Engine::Postgres { "SELECT 1" } else { "SELECT 1 FROM DUAL" }
}

/// A profile whose server sessions only this test opens: PostgreSQL by a
/// unique application name, MariaDB by a current database no other live
/// test uses.
fn lanes_profile(engine: Engine, tag: &str) -> ConnectionProfile {
    let mut p = profile(engine);
    match engine {
        Engine::Postgres => p.engine_settings.postgres.application_name = tag.to_string(),
        _ => p.database = "information_schema".into(),
    }
    p
}

/// The server sessions of [`lanes_profile`]'s connections.
async fn server_sessions(admin: &Connection, engine: Engine, tag: &str) -> usize {
    let sql = match engine {
        Engine::Postgres => format!("SELECT count(*) FROM pg_stat_activity WHERE application_name = '{tag}'"),
        _ => "SELECT COUNT(*) FROM information_schema.PROCESSLIST WHERE USER = 'jnana' AND DB = 'information_schema' AND ID <> CONNECTION_ID()".to_string(),
    };
    count(admin, &sql).await.parse().unwrap_or(0)
}

async fn lanes_and_cancel(engine: Engine) {
    let log = ActivityLog::default();
    let admin = step("connect admin", Connection::open(profile(engine), log.clone())).await.expect("connect");
    let tag = format!("jnana-lanes-{}", &uuid::Uuid::new_v4().simple().to_string()[..8]);
    assert_eq!(server_sessions(&admin, engine, &tag).await, 0);
    let conn = step("connect", Connection::open(lanes_profile(engine, &tag), log.clone())).await.expect("connect");
    assert_eq!(conn.capabilities().cancel, jnana_db::CancelPath::ControlSession);
    assert_eq!(server_sessions(&admin, engine, &tag).await, 2, "S1 + the control lane");
    step("first metadata read", objects(&conn)).await.expect("objects");
    assert_eq!(server_sessions(&admin, engine, &tag).await, 3, "+ the metadata session");

    // RunHandle::cancel ends a 30 s sleep within 2 s.
    let (handle, done) = conn.s1().start_script(&sleep_sql(engine, 30), 10, RunRequest::you());
    tokio::time::sleep(Duration::from_millis(800)).await;
    let started = Instant::now();
    step("cancel", handle.cancel()).await.expect("cancel");
    let r = step("cancelled run", done).await.expect("ran").ran().expect("ran");
    assert!(started.elapsed() < Duration::from_secs(2), "cancel took {:?}", started.elapsed());
    assert!(matches!(r[0].outcome, Outcome::Error(_)), "{r:?}");
    drop(handle);

    // Dropping the handle mid-run cancels; the session is usable after.
    let (handle, done) = conn.s1().start_script(&sleep_sql(engine, 30), 10, RunRequest::you());
    tokio::time::sleep(Duration::from_millis(800)).await;
    let started = Instant::now();
    drop(handle);
    let _ = step("drained run", done).await;
    assert!(started.elapsed() < Duration::from_secs(3), "drain took {:?}", started.elapsed());
    let r = one(&conn, ping_sql(engine), 10).await;
    assert_eq!(rows(&r).row_count(), 1, "usable after a dropped run");

    // A write dropped before it changed anything: Jnana's own BEGIN is
    // rolled back with it, so no transaction is left open.
    if engine == Engine::Postgres {
        let write = "UPDATE customers SET full_name = full_name WHERE pg_sleep(30)::text = 'x'";
        let (handle, done) = conn.s1().start_script(write, 10, RunRequest::you());
        tokio::time::sleep(Duration::from_millis(800)).await;
        assert!(conn.snapshot().txn.is_some(), "the write waits in Jnana's transaction");
        drop(handle);
        let _ = step("drained write", done).await;
        assert!(conn.snapshot().txn.is_none(), "nothing left open: {:?}", conn.snapshot().txn);
        let r = one(&conn, ping_sql(engine), 10).await;
        assert_eq!(rows(&r).row_count(), 1, "usable after a dropped write");
    }

    // With 20 detail reads queued on the metadata lane, a cancel still lands.
    let tickets: Vec<_> = (0..20)
        .map(|_| conn.table_details_part("shop", "customers", ObjectKind::Table, DetailsPart::Columns, MetaRequest::later()))
        .collect();
    let (handle, done) = conn.s1().start_script(&sleep_sql(engine, 30), 10, RunRequest::you());
    tokio::time::sleep(Duration::from_millis(800)).await;
    let started = Instant::now();
    step("cancel behind metadata", handle.cancel()).await.expect("cancel");
    let _ = step("cancelled run", done).await;
    assert!(started.elapsed() < Duration::from_secs(2), "cancel took {:?}", started.elapsed());
    drop(tickets);

    // A sink stopped early cancels through the control lane (no session).
    let big = match engine {
        Engine::Postgres => "SELECT g FROM generate_series(1, 2000000) g",
        _ => "SELECT 1 FROM information_schema.COLUMNS a, information_schema.COLUMNS b",
    };
    let seen = log.last_seq();
    let r = one(&conn, big, 10).await;
    assert!(rows(&r).truncated);
    let lane_cancel = log
        .since(seen)
        .into_iter()
        .any(|e| e.session.is_none() && (e.sql.contains("pg_cancel_backend") || e.sql.starts_with("KILL QUERY")));
    assert!(lane_cancel, "the early stop's cancel came from the lane");
    conn.close().await;
    admin.close().await;
}

/// A Stop right behind the statement's start reaches the server before the
/// statement does, is lost there, and goes again until the statement ends.
#[test]
fn live_a_stop_that_overtakes_its_statement_still_stops_it() {
    if !enabled() {
        return;
    }
    block_on(async {
        for engine in [Engine::Postgres, Engine::MySql] {
            let conn = step("connect", Connection::open(profile(engine), ActivityLog::default())).await.expect("connect");
            for micros in (0..40).map(|n| n * 75) {
                let (handle, done) = conn.s1().start_script(&sleep_sql(engine, 20), 10, RunRequest::you());
                tokio::time::sleep(Duration::from_micros(micros)).await;
                // Before anything was sent there is nothing to cancel, and the
                // run is held back: only that it ends counts here.
                let stopped = step("cancel", handle.cancel()).await;
                assert!(matches!(stopped, Ok(()) | Err(jnana_db::CancelError::NotRunning)), "{engine:?} at {micros} us: {stopped:?}");
                let started = Instant::now();
                let _ = step("it ends", done).await;
                assert!(started.elapsed() < Duration::from_secs(8), "{engine:?} at {micros} us: {:?}", started.elapsed());
            }
            conn.close().await;
        }
    });
}

#[test]
fn live_lanes_and_cancel() {
    if !enabled() {
        return;
    }
    block_on(async {
        lanes_and_cancel(Engine::Postgres).await;
        lanes_and_cancel(Engine::MySql).await;
    });
}

#[test]
fn live_oracle_cancel_capability() {
    if !enabled() || !oracle_up() {
        return;
    }
    block_on(async {
        let log = ActivityLog::default();
        if jnana_db::control::oracle_break_trusted() {
            eprintln!("skipped: with the break verified, the break test covers this server");
            return;
        }
        // With ALTER SYSTEM the control session cancels; without it the
        // capability names the missing privilege.
        let conn = step("connect", Connection::open(profile(Engine::Oracle), log.clone())).await.expect("connect");
        // The version comes from the server (the driver leaves it empty), so
        // the pre-18 guard of the cancel path can see it.
        let version = conn.server_info().version;
        assert!(version.trim_start_matches("Oracle").trim().split('.').next().is_some_and(|m| m.parse::<u32>().is_ok_and(|m| m >= 18)), "{version}");
        if oracle_alter_system(&conn).await {
            assert_eq!(conn.capabilities().cancel, jnana_db::CancelPath::ControlSession);
            let (handle, done) = conn.s1().start_script(&sleep_sql(Engine::Oracle, 30), 10, RunRequest::you());
            tokio::time::sleep(Duration::from_millis(1000)).await;
            step("cancel", handle.cancel()).await.expect("cancel");
            let r = step("cancelled", done).await.expect("ran").ran().expect("ran");
            assert!(matches!(r[0].outcome, Outcome::Error(_)), "{r:?}");
            drop(handle);
        } else {
            // Without the privilege the capability says so, naming it.
            match conn.capabilities().cancel {
                jnana_db::CancelPath::Unavailable(jnana_db::CancelUnavailable::NoPrivilege { privilege, .. }) => {
                    assert_eq!(privilege, "ALTER SYSTEM");
                }
                other => panic!("without ALTER SYSTEM: {other:?}"),
            }
            eprintln!("skipped the control-session cancel: the test user has no ALTER SYSTEM (GRANT ALTER SYSTEM TO jnana to run it)");
        }

        // The metadata session survives a ticket dropped mid-DBMS_METADATA.
        let t = conn.table_details_part("JNANA", "CUSTOMERS", ObjectKind::Table, DetailsPart::Ddl, MetaRequest::now(None));
        tokio::time::sleep(Duration::from_millis(30)).await;
        drop(t);
        // Fresh: never joins the dropped read if that one is still running.
        let ddl = step("ddl after a dropped ticket", conn.table_details_part("JNANA", "CUSTOMERS", ObjectKind::Table, DetailsPart::Ddl, MetaRequest::now(None).fresh()))
            .await
            .expect("ddl");
        assert!(ddl.details.ddl.as_ref().is_ok_and(|d| d.to_ascii_uppercase().contains("CREATE TABLE")), "{:?}", ddl.details.ddl);
        conn.close().await;

        // A user without ALTER SYSTEM (JNANA_ORACLE_NOPRIV="user/password"):
        // cancel is unavailable, and a dropped run drains.
        let Ok(nopriv) = std::env::var("JNANA_ORACLE_NOPRIV") else {
            eprintln!("skipped the no-privilege case: set JNANA_ORACLE_NOPRIV=user/password");
            return;
        };
        let (user, password) = nopriv.split_once('/').expect("user/password");
        let mut p = profile(Engine::Oracle);
        (p.user, p.password) = (user.into(), password.into());
        let conn = step("connect", Connection::open(p, log.clone())).await.expect("connect");
        assert!(
            matches!(conn.capabilities().cancel, jnana_db::CancelPath::Unavailable(jnana_db::CancelUnavailable::NoPrivilege { .. })),
            "{:?}",
            conn.capabilities()
        );
        let (handle, done) = conn.s1().start_script(&sleep_sql(Engine::Oracle, 3), 10, RunRequest::you());
        tokio::time::sleep(Duration::from_millis(500)).await;
        drop(handle);
        let _ = step("drained", done).await;
        let r = one(&conn, "SELECT 1 FROM DUAL", 10).await;
        assert_eq!(rows(&r).row_count(), 1, "usable after the drain");
        // While rows are being fetched the loop stops itself, privilege or
        // not: the cancel says so and isn't refused.
        let sql = "SELECT level, RPAD('x', 200, 'x') FROM dual CONNECT BY level <= 20000000";
        let (tx, mut rx) = tokio::sync::mpsc::channel(4);
        let (handle, done) = conn.s1().start_streaming(sql, 20_000_000, RunRequest::you(), tx);
        while let Some(ev) = step("first rows", rx.recv()).await {
            if matches!(ev, StreamEvent::Rows { .. }) {
                break;
            }
        }
        step("cancel", handle.cancel()).await.unwrap_or_else(|e| panic!("cancel: {e:#}"));
        let mut ended = None;
        while let Some(ev) = step("the stream ends", rx.recv()).await {
            if let StreamEvent::Done { summary, .. } = ev {
                ended = Some(summary);
            }
        }
        let _ = step("run done", done).await;
        drop(handle);
        let ended = ended.expect("a Done");
        assert_eq!(ended.error_kind, Some(jnana_db::ErrorKind::Cancelled), "{:?}", ended.outcome);
        conn.close().await;
    });
}

/// The statement time limit of a user without ALTER SYSTEM
/// (JNANA_ORACLE_NOPRIV="user/password", with CREATE TABLE): with a change
/// open the connection is not closed, the limit is said, and an agent may
/// not stop it; with none it closes, as it always did.
#[test]
fn live_oracle_time_limit_keeps_an_open_change() {
    if !enabled() || !oracle_up() {
        return;
    }
    let Ok(nopriv) = std::env::var("JNANA_ORACLE_NOPRIV") else {
        eprintln!("skipped: set JNANA_ORACLE_NOPRIV=user/password");
        return;
    };
    block_on(async {
        let (user, password) = nopriv.split_once('/').expect("user/password");
        let mut p = profile(Engine::Oracle);
        (p.user, p.password) = (user.into(), password.into());
        p.statement_timeout = Some(Duration::from_secs(2));
        let conn = step("connect", Connection::open(p, ActivityLog::default())).await.expect("connect");
        scratch(&conn, Engine::Oracle, "jnana_tt_limit").await;
        one(&conn, "INSERT INTO jnana_tt_limit (id, v) VALUES (3, 3)", 0).await;
        let (handle, done) = conn.s1().start_script(&sleep_sql(Engine::Oracle, 6), 10, RunRequest::you());
        tokio::time::sleep(Duration::from_secs(4)).await;
        let words = conn.s1().past_limit().expect("said at the limit");
        assert!(words.starts_with("The time limit of 2 s has passed.") && words.ends_with("undo your open change."), "{words}");
        let agent = step("agent's stop", handle.cancel_by(jnana_db::CancelledBy::Agent("RaviBot".into()))).await;
        assert_eq!(agent, Err(jnana_db::CancelError::PersonOnly(words.to_string())));
        let r = step("it finishes", done).await.expect("ran").ran().expect("ran");
        drop(handle);
        assert!(!matches!(r[0].outcome, Outcome::Error(_)), "{r:?}");
        assert_eq!(count(&conn, "SELECT COUNT(*) FROM jnana_tt_limit").await, "3", "the open change stays");
        let t = conn.snapshot().txn.expect("the transaction stays");
        step("rollback", conn.rollback(t.id)).await.expect("rollback");
        // Nothing open before it: the limit ends the wait and closes, also
        // for a block, whose own work goes with it.
        let started = Instant::now();
        let r = one(&conn, &sleep_sql(Engine::Oracle, 6), 10).await;
        assert!(started.elapsed() < Duration::from_secs(5), "{:?}", started.elapsed());
        let said = format!("{:?}", r.outcome);
        assert!(said.contains("The connection was closed. What this statement changed and had not committed is undone."), "{said}");
        assert!(said.contains("The statement timeout of 2 s ran out."), "{said}");
        conn.close().await;
        let mut p = profile(Engine::Oracle);
        (p.user, p.password) = (user.into(), password.into());
        let conn = step("connect again", Connection::open(p, ActivityLog::default())).await.expect("connect");
        apply(&conn, "DROP TABLE jnana_tt_limit").await;
        conn.close().await;
    });
}

/// The break's evidence: `JNANA_ORACLE_BREAK=1` turns it on for this run.
/// Every one of the `oracle_break_*` tests must pass on every Oracle version
/// and setup before `control::ORACLE_BREAK_VERIFIED` is set.
fn break_on() -> bool {
    if !enabled() || !oracle_up() {
        return false;
    }
    if !jnana_db::control::oracle_break_trusted() {
        eprintln!("skipped: set JNANA_ORACLE_BREAK=1 to try the break path");
        return false;
    }
    true
}

/// Starts `sql`, breaks it after a second, and expects ORA-01013 within
/// three seconds.
async fn break_one(conn: &Connection, what: &str, sql: &str) {
    let (handle, done) = conn.s1().start_script(sql, 1_000_000, RunRequest::you());
    tokio::time::sleep(Duration::from_millis(1000)).await;
    let started = Instant::now();
    step("break", handle.cancel()).await.expect("break");
    let r = step(what, done).await.expect("ran").ran().expect("ran");
    assert!(started.elapsed() < Duration::from_secs(3), "{what}: {:?}", started.elapsed());
    assert!(r.iter().any(|r| matches!(&r.outcome, Outcome::Error(e) if e.contains("ORA-01013"))), "{what}: {r:?}");
}

async fn still_usable(conn: &Connection, what: &str) {
    for _ in 0..2 {
        let r = one(conn, "SELECT 1 FROM DUAL", 10).await;
        assert_eq!(rows(&r).row_count(), 1, "usable after {what}");
    }
}

async fn break_connection() -> Arc<Connection> {
    let conn = connected(Engine::Oracle).await;
    assert_eq!(conn.capabilities().cancel, jnana_db::CancelPath::Break);
    conn
}

#[test]
fn oracle_break_interrupts_sleep_and_session_stays_usable() {
    if !break_on() {
        return;
    }
    block_on(async {
        let conn = break_connection().await;
        break_one(&conn, "a sleep", &sleep_sql(Engine::Oracle, 30)).await;
        still_usable(&conn, "a sleep").await;
        break_one(&conn, "a second sleep", &sleep_sql(Engine::Oracle, 30)).await;
        still_usable(&conn, "two breaks in a row").await;
        conn.close().await;
    });
}

#[test]
fn oracle_break_interrupts_a_lock_wait() {
    if !break_on() {
        return;
    }
    block_on(async {
        let holder = connected(Engine::Oracle).await;
        scratch(&holder, Engine::Oracle, "jnana_break_lock").await;
        // Left uncommitted on purpose: the row stays locked.
        let held = one(&holder, "UPDATE jnana_break_lock SET v = 10 WHERE id = 1", 0).await;
        assert!(!matches!(held.outcome, Outcome::Error(_)), "{held:?}");
        let conn = break_connection().await;
        break_one(&conn, "a lock wait", "UPDATE jnana_break_lock SET v = 20 WHERE id = 1").await;
        still_usable(&conn, "a lock wait").await;
        conn.close().await;
        holder.close().await;
    });
}

#[test]
fn oracle_break_interrupts_a_long_select_and_a_fetch() {
    if !break_on() {
        return;
    }
    block_on(async {
        let conn = break_connection().await;
        // Nothing comes back for minutes: broken before the first row.
        break_one(
            &conn,
            "a long select",
            "SELECT COUNT(*) FROM all_objects a, all_objects b, all_objects c",
        )
        .await;
        still_usable(&conn, "a long select").await;
        // Rows stream for long: broken between and during fetches.
        break_one(&conn, "a fetch", "SELECT LEVEL, RPAD('x', 4000, 'x') FROM dual CONNECT BY LEVEL <= 1000000").await;
        still_usable(&conn, "a fetch").await;
        conn.close().await;
    });
}

/// A break that reaches the server after the statement's answer must not
/// fail the next statement. The delays straddle the answer of a one second
/// sleep.
#[test]
fn oracle_break_after_the_answer_leaves_the_next_statement_alone() {
    if !break_on() {
        return;
    }
    block_on(async {
        let conn = break_connection().await;
        for delay in [900, 990, 1000, 1005, 1010, 1020, 1050] {
            let (handle, done) = conn.s1().start_script(&sleep_sql(Engine::Oracle, 1), 10, RunRequest::you());
            tokio::time::sleep(Duration::from_millis(delay)).await;
            let _ = step("late break", handle.cancel()).await;
            let _ = step("answered", done).await;
            still_usable(&conn, &format!("a break after {delay} ms")).await;
        }
        conn.close().await;
    });
}

async fn sessions_per_tab(engine: Engine) {
    let log = ActivityLog::default();
    let admin = step("connect admin", Connection::open(profile(engine), log.clone())).await.expect("connect");
    let table = "jnana_sessions";
    scratch(&admin, engine, table).await;
    let mut p = profile(engine);
    p.confirm_commits = true;
    p.max_sessions = 3;
    let conn = step("connect", Connection::open(p, log.clone())).await.expect("connect");
    let mut events = conn.events();
    assert!(matches!(events.try_recv(), Some(ConnectionEvent::Capabilities(c)) if c.session_limit == 3));
    // Three tabs borrow three connections (S1, then two opened for them).
    let (ta, tb, tc) = (Tab::new(&conn, 1), Tab::new(&conn, 2), Tab::new(&conn, 3));
    let la = ta.lease().await;
    let lb = tb.lease().await;
    let lc = tc.lease().await;
    let (s2, s3): (Arc<UserSession>, Arc<UserSession>) = ((*lb).clone(), (*lc).clone());
    assert_eq!((la.id.number(), s2.id.number(), s3.id.number()), (1, 2, 3));
    // The limit holds: a 4th and a 5th tab wait, first in, first out.
    let (td, te) = (Tab::new(&conn, 4), Tab::new(&conn, 5));
    let wd = conn.acquire(td.who);
    let we = conn.acquire(te.who);
    assert!(!wd.is_ready() && !we.is_ready());
    assert_eq!(conn.pool().waiting, vec![td.who, te.who]);
    assert_eq!(conn.pool().open(), 3);
    let s1 = la.id;
    drop(la);
    let ld = step("D's turn", wd).await.expect("granted");
    assert_eq!(ld.id, s1, "the first in line gets the connection given back");
    until("E still waits", || conn.pool().waiting == vec![te.who]).await;
    drop(we);
    until("E left the line", || conn.pool().waiting.is_empty()).await;
    drop(ld);

    let run = |s: &Arc<UserSession>, sql: String| {
        let s = s.clone();
        async move {
            let (h, done) = s.start_script(&sql, 10, RunRequest::you());
            let r = match done.await.expect("ran") {
                Gated::Ran(r) => r,
                Gated::NeedsConfirmation(c) => {
                    let (h2, d2) = s.start_script(&sql, 10, RunRequest::with_token(Some(c.token)));
                    let r = d2.await.expect("ran").ran().expect("confirmed");
                    drop(h2);
                    r
                }
                Gated::Refused(r) => panic!("{sql}: {r}"),
            };
            drop(h);
            r
        }
    };
    let read = |s: &Arc<UserSession>| run(s, format!("SELECT v FROM {table} WHERE id = 1"));
    let cell = |r: Vec<StatementResult>| rows(&r[0]).cell(0, 0).unwrap_or_default().to_string();

    // An UPDATE in S2 is invisible to S3; S3's Commit commits none of it.
    run(&s2, format!("UPDATE {table} SET v = 42 WHERE id = 1")).await;
    let s2_txn = s2.snapshot().txn.expect("S2 holds a transaction").id;
    assert_eq!(cell(read(&s3).await), "1", "S3 does not see S2's write");
    run(&s3, format!("UPDATE {table} SET v = 7 WHERE id = 2")).await;
    let s3_txn = s3.snapshot().txn.expect("S3 holds a transaction").id;
    assert_ne!(s2_txn, s3_txn);
    assert!(matches!(s3.commit(s2_txn).await, Err(TxnError::Gone)), "S2's transaction is not S3's");
    step("commit S3", s3.commit(s3_txn)).await.expect("commit S3");
    assert_eq!(count(&admin, &format!("SELECT v FROM {table} WHERE id = 1")).await, "1", "S2's write is not committed");
    step("roll back S2", s2.rollback(s2_txn)).await.expect("rollback S2");

    // Killing S2's backend loses S2 only (Oracle needs ALTER SYSTEM).
    if engine == Engine::Oracle && !oracle_alter_system(&admin).await {
        eprintln!("skipped losing S2 on Oracle: the test user has no ALTER SYSTEM");
    } else {
        let id = s2.server_info().session_id;
        let kill_sql = match engine {
            Engine::Postgres => format!("SELECT pg_terminate_backend({id})"),
            Engine::MySql => format!("KILL {id}"),
            Engine::Oracle => format!("ALTER SYSTEM KILL SESSION '{id}' IMMEDIATE"),
        };
        let killed = apply(&admin, &kill_sql).await;
        assert_killed(engine, &admin, &id, &killed).await;
        assert!(!step("S2 alive?", s2.check_alive()).await, "{}: S2 survived the kill", engine.label());
        assert_eq!(s2.snapshot().link, Link::Lost);
        assert_eq!(s3.snapshot().epoch, Epoch::FIRST);
        assert_eq!(s3.snapshot().link, Link::Connected);
        let seen: Vec<ConnectionEvent> = std::iter::from_fn(|| events.try_recv()).collect();
        let lost: Vec<SessionId> = seen
            .iter()
            .filter_map(|e| match e {
                ConnectionEvent::Session { session, event: SessionEvent::SessionLost { .. } } => Some(*session),
                _ => None,
            })
            .collect();
        assert_eq!(lost, vec![s2.id], "{seen:?}");
    }
    // B lets go: a lost connection closes (it would be replaced if needed).
    drop(lb);
    until("S2 closed", || conn.session(s2.id).is_none() || s2.snapshot().link == Link::Connected).await;

    // S3's open transaction pins it to C; C closing (release) closes it and
    // commits nothing.
    run(&s3, format!("UPDATE {table} SET v = 99 WHERE id = 2")).await;
    drop(lc);
    until("pinned to C", || tc.held().is_some_and(|c| c.pin == Some(Pin::Transaction))).await;
    conn.release(tc.who);
    until("S3 closed", || conn.session(s3.id).is_none()).await;
    assert_eq!(count(&admin, &format!("SELECT v FROM {table} WHERE id = 2")).await, "7");
    conn.close().await;
    admin.close().await;
}

#[test]
fn live_sessions_per_tab() {
    if !enabled() {
        return;
    }
    block_on(async {
        sessions_per_tab(Engine::Postgres).await;
        sessions_per_tab(Engine::MySql).await;
        if oracle_up() {
            sessions_per_tab(Engine::Oracle).await;
        }
    });
}

// ---------------------------------------------------------------------------
// The query connection pool (phase 5a)
// ---------------------------------------------------------------------------

/// The pool on a real server: affinity, pins by a transaction and by a
/// session-state statement, the limit and its line, release, the UI
/// connection outside the limit, and idle reaping keeping one open.
async fn pool_live(engine: Engine) {
    let log = ActivityLog::default();
    let admin = step("connect admin", Connection::open(profile(engine), log.clone())).await.expect("connect");
    let table = "jnana_pool";
    scratch(&admin, engine, table).await;
    let mut p = profile(engine);
    p.max_sessions = 2;
    let conn = step("connect", Connection::open(p, log.clone())).await.expect("connect");
    let ping = if engine == Engine::Postgres { "SELECT 1" } else { "SELECT 1 FROM DUAL" };
    let (a, b, c) = (Tab::new(&conn, 1), Tab::new(&conn, 2), Tab::new(&conn, 3));

    // Affinity: each tab gets back the connection it used last.
    let la = a.lease().await;
    let a_id = la.id;
    let b_id = b.lease().await.id;
    assert_ne!(a_id, b_id);
    drop(la);
    for _ in 0..2 {
        assert_eq!(b.lease().await.id, b_id);
        assert_eq!(a.lease().await.id, a_id);
    }
    assert!(a.held().is_none() && b.held().is_none(), "free between runs");

    // A transaction pins A's connection until Commit.
    if engine != Engine::Oracle {
        a.one("BEGIN").await;
    }
    a.one(&format!("UPDATE {table} SET v = 3 WHERE id = 1")).await;
    let held = a.held().expect("pinned");
    assert_eq!((held.session, held.pin.clone()), (a_id, Some(Pin::Transaction)));
    assert_eq!(rows(&b.one(ping).await).row_count(), 1, "B runs on its own connection");
    assert_eq!(b.held(), None);
    let s = conn.session(a_id).expect("open");
    let txn = s.snapshot().txn.expect("open").id;
    step("commit", s.commit(txn)).await.expect("commit");
    until("Commit releases it", || a.held().is_none()).await;

    // A session-state statement pins B's connection until its tab closes.
    let set = match engine {
        Engine::Postgres => "SET search_path TO public",
        Engine::MySql => "SET @jnana_pool = 1",
        Engine::Oracle => "ALTER SESSION SET NLS_DATE_FORMAT = 'YYYY-MM-DD'",
    };
    b.one(set).await;
    let held = b.held().expect("pinned");
    assert!(matches!(&held.pin, Some(Pin::State(why)) if why.starts_with("SET") || why.starts_with("ALTER SESSION")), "{held:?}");
    assert_eq!(held.session, b_id);

    // At the limit (B pinned, A running) a third tab waits for A's.
    let la = a.lease().await;
    assert_eq!(la.id, a_id);
    let wc = conn.acquire(c.who);
    assert!(!wc.is_ready(), "both connections are taken");
    assert_eq!(conn.pool().waiting, vec![c.who]);
    drop(la);
    let lc = step("C's turn", wc).await.expect("granted");
    assert_eq!(lc.id, a_id);

    // The UI connection is outside the limit: the schema reads while every
    // query connection is taken.
    assert_eq!(conn.pool().open(), 2);
    let objs = step("schema read", objects(&conn)).await.expect("read");
    assert!(!objs.is_empty());
    assert_eq!(conn.pool().open(), 2, "the read took no query connection");
    let mut events = conn.events();
    let ui = std::iter::from_fn(|| events.try_recv()).find_map(|e| match e {
        ConnectionEvent::UiConnection(u) => Some(u),
        _ => None,
    });
    assert!(ui.is_some_and(|u| u.open && u.session_id.is_some()), "the UI connection is open, with its own id");
    drop(lc);

    // B's tab closes: the connection with its state closes with it.
    conn.release(b.who);
    until("B's connection closed", || conn.session(b_id).is_none()).await;

    // Idle connections close (here after 1 s), keeping one open.
    let ld = Tab::new(&conn, 4).lease().await;
    let le = Tab::new(&conn, 5).lease().await;
    assert_eq!(conn.pool().open(), 2);
    drop((ld, le));
    conn.set_idle_close(Duration::from_secs(1));
    until("reaped", || conn.pool().open() == 1).await;
    tokio::time::sleep(Duration::from_millis(1500)).await;
    assert_eq!(conn.pool().open(), 1, "one stays open");
    assert_eq!(rows(&a.one(ping).await).row_count(), 1);

    conn.close().await;
    apply(&admin, &format!("DROP TABLE {table}")).await;
    admin.close().await;
}

#[test]
fn live_pool() {
    if !enabled() {
        return;
    }
    block_on(async {
        pool_live(Engine::Postgres).await;
        pool_live(Engine::MySql).await;
        if oracle_up() {
            pool_live(Engine::Oracle).await;
        }
    });
}

// ---------------------------------------------------------------------------
// Bound edits (phase 4 batch C, 6.2)
// ---------------------------------------------------------------------------

/// Applies one change to `target` as the grid would, with bound values.
async fn apply_one(conn: &Connection, target: &jnana_db::sql::TableRef, change: jnana_db::sql::RowChange) -> anyhow::Result<()> {
    let r = one(conn, &jnana_db::sql::table_query(conn.engine(), target, &jnana_db::sql::TableQuery::default()), 100).await;
    let columns = rows(&r).columns.clone();
    conn.apply_edits(target, &columns, &[0], &[change]).await.map(|_| ())
}

fn update(id: &str, col: usize, value: Option<&str>) -> jnana_db::sql::RowChange {
    jnana_db::sql::RowChange::Update { key: vec![Some(id.into())], values: vec![(col, value.map(str::to_string))] }
}

/// Values round-trip through binds; an over-long value is the server's
/// error, never truncated; the log holds placeholders and values.
async fn bound_round_trips(engine: Engine, target: jnana_db::sql::TableRef, create: &str, drop: &str) {
    let log = ActivityLog::default();
    let conn = step("connect", Connection::open(profile(engine), log.clone())).await.expect("connect");
    let _ = apply(&conn, drop).await;
    let r = apply(&conn, create).await;
    assert!(!matches!(r.outcome, Outcome::Error(_)), "{r:?}");
    let insert = format!("INSERT INTO {} (id, note) VALUES (1, 'a')", target.qualified(engine));
    assert!(!matches!(apply(&conn, &insert).await.outcome, Outcome::Error(_)));
    let select = format!("SELECT note FROM {} WHERE id = 1", target.qualified(engine));
    for value in ["it's", "back\\slash", "ünïcødé ✓", "x'); DROP TABLE t; --"] {
        step("apply", apply_one(&conn, &target, update("1", 1, Some(value)))).await.expect("bound update");
        assert_eq!(rows(&one(&conn, &select, 1).await).cell(0, 0), Some(value), "{engine:?} round trip of {value:?}");
    }
    step("apply null", apply_one(&conn, &target, update("1", 1, None))).await.expect("null");
    assert_eq!(rows(&one(&conn, &select, 1).await).cell(0, 0), None);
    // Over-long: the server's error, rolled back.
    let too_long = "x".repeat(41);
    let err = step("too long", apply_one(&conn, &target, update("1", 1, Some(&too_long)))).await.expect_err("too long");
    eprintln!("{engine:?} over-long: {err:#}");
    assert!(!conn.in_transaction());
    // The log: placeholders in `sql`, the values beside them.
    let bound = log.since(0).into_iter().rev().find(|e| e.binds.is_some()).expect("a bound entry");
    assert!(!bound.sql.contains("it's"), "{}", bound.sql);
    let _ = apply(&conn, drop).await;
    step("close", conn.close()).await;
}

#[test]
fn live_bound_edits() {
    if !enabled() {
        return;
    }
    use jnana_db::sql::TableRef;
    block_on(async {
        bound_round_trips(
            Engine::Postgres,
            TableRef::new("public", "jnana_bind_test"),
            "CREATE TABLE jnana_bind_test (id int PRIMARY KEY, note varchar(40))",
            "DROP TABLE IF EXISTS jnana_bind_test",
        )
        .await;
        // 50 bound edits leave no prepared statement behind.
        let conn = step("connect", Connection::open(profile(Engine::Postgres), ActivityLog::default())).await.expect("connect");
        let target = TableRef::new("public", "jnana_bind_prep");
        let _ = conn.run_script("DROP TABLE IF EXISTS jnana_bind_prep", 1, RunRequest::you()).await;
        commit_open(&conn).await;
        apply(&conn, "CREATE TABLE jnana_bind_prep (id int PRIMARY KEY, n int)").await;
        apply(&conn, "INSERT INTO jnana_bind_prep VALUES (1, 0)").await;
        for i in 0..50 {
            apply_one(&conn, &target, update("1", 1, Some(&i.to_string()))).await.expect("update");
        }
        assert_eq!(count(&conn, "SELECT count(*) FROM pg_prepared_statements").await, "0");
        let _ = conn.run_script("DROP TABLE jnana_bind_prep", 1, RunRequest::you()).await;
        commit_open(&conn).await;
        conn.close().await;

        bound_round_trips(
            Engine::MySql,
            TableRef::new("shop", "jnana_bind_test"),
            "CREATE TABLE jnana_bind_test (id int PRIMARY KEY, note varchar(40))",
            "DROP TABLE IF EXISTS jnana_bind_test",
        )
        .await;
        // NO_BACKSLASH_ESCAPES: a backslash round-trips and the preview matches.
        let mut p = profile(Engine::MySql);
        p.engine_settings.mysql.sql_mode = "STRICT_TRANS_TABLES,NO_BACKSLASH_ESCAPES".into();
        let conn = step("connect", Connection::open(p, ActivityLog::default())).await.expect("connect");
        assert!(!conn.s1().literal_style().mysql_backslash_escapes);
        let target = TableRef::new("shop", "jnana_bind_nbe");
        let _ = conn.run_script("DROP TABLE IF EXISTS jnana_bind_nbe", 1, RunRequest::you()).await;
        commit_open(&conn).await;
        apply(&conn, "CREATE TABLE jnana_bind_nbe (id int PRIMARY KEY, note varchar(40))").await;
        apply(&conn, "INSERT INTO jnana_bind_nbe VALUES (1, 'a')").await;
        apply_one(&conn, &target, update("1", 1, Some("a\\b"))).await.expect("update");
        assert_eq!(rows(&one(&conn, "SELECT note FROM jnana_bind_nbe", 1).await).cell(0, 0), Some("a\\b"));
        let _ = conn.run_script("DROP TABLE jnana_bind_nbe", 1, RunRequest::you()).await;
        commit_open(&conn).await;
        conn.close().await;

        if !oracle_up() {
            return;
        }
        bound_round_trips(
            Engine::Oracle,
            TableRef::new("JNANA", "JNANA_BIND_TEST"),
            "CREATE TABLE jnana_bind_test (id NUMBER PRIMARY KEY, note VARCHAR2(40))",
            "DROP TABLE jnana_bind_test",
        )
        .await;
        // NLS: 1.5 is stored as 1.5 under a comma decimal separator.
        let mut p = profile(Engine::Oracle);
        p.engine_settings.oracle.nls = vec![("NLS_NUMERIC_CHARACTERS".into(), ",.".into())];
        let conn = step("connect", Connection::open(p, ActivityLog::default())).await.expect("connect");
        let target = TableRef::new("JNANA", "JNANA_BIND_NLS");
        let _ = conn.run_script("DROP TABLE jnana_bind_nls", 1, RunRequest::you()).await;
        one(&conn, "CREATE TABLE jnana_bind_nls (id NUMBER PRIMARY KEY, n NUMBER, d DATE)", 1).await;
        one(&conn, "INSERT INTO jnana_bind_nls (id) VALUES (1)", 1).await;
        if let Some(t) = conn.snapshot().txn {
            conn.commit(t.id).await.expect("commit");
        }
        apply_one(&conn, &target, update("1", 1, Some("1.5"))).await.expect("number");
        assert_eq!(count(&conn, "SELECT TO_CHAR(n, 'FM9D9', 'NLS_NUMERIC_CHARACTERS=''.,''') FROM jnana_bind_nls").await, "1.5");
        apply_one(&conn, &target, update("1", 2, Some("2026-11-30 19:21:56"))).await.expect("date");
        assert_eq!(count(&conn, "SELECT TO_CHAR(d, 'YYYY-MM-DD HH24:MI:SS') FROM jnana_bind_nls").await, "2026-11-30 19:21:56");
        let _ = conn.run_script("DROP TABLE jnana_bind_nls", 1, RunRequest::you()).await;
        conn.close().await;
    });
}

// ---------------------------------------------------------------------------
// Module sweep (5 Dec 2026): type decoding, introspection after DDL, cancel
// mid-stream, uncommitted state.
// ---------------------------------------------------------------------------

/// Each cell of `sql`'s only row against `want` (`None`: NULL); every
/// mismatch is collected, so one run shows them all.
async fn cells_are(conn: &Connection, what: &str, sql: &str, want: &[(&str, Option<&str>)], bad: &mut Vec<String>) {
    let r = one(conn, sql, 10).await;
    let rs = match &r.outcome {
        Outcome::Rows(rs) => rs,
        other => {
            bad.push(format!("{what}: {other:?}"));
            return;
        }
    };
    for (i, (name, expected)) in want.iter().enumerate() {
        let got = rs.cell(0, i);
        if got != *expected {
            bad.push(format!("{what} {name}: got {got:?}, want {expected:?} (type {})", rs.columns[i].type_name));
        }
    }
}

const UNICODE: &str = "😀 日本語 é ß";

async fn type_decoding(engine: Engine, bad: &mut Vec<String>) {
    let conn = step("connect", Connection::open(profile(engine), ActivityLog::default())).await.expect("connect");
    let what = engine.label();
    match engine {
        Engine::Postgres => {
            one(&conn, "SET TIME ZONE 'Asia/Kolkata'", 0).await;
            let sql = format!(
                "SELECT NULL::int AS n, 12345678901234567890.123456789::numeric AS big, (-0.5)::numeric AS neg, \
                 'NaN'::numeric AS nan, 1e300::float8 AS f, \
                 TIMESTAMPTZ '2026-12-04 18:31:49.407978+05:30' AS tz, TIMESTAMP '2026-12-04 18:31:49.407978' AS ts, \
                 DATE '0001-01-01' AS d, '{UNICODE}'::text AS u, '\\xdeadbeef'::bytea AS b, true AS t, false AS f2, \
                 '{{\"a\":[1,2]}}'::jsonb AS j, ARRAY[1,NULL,3] AS arr, interval '1 day 02:03:04' AS iv, \
                 'a0eebc99-9c0b-4ef8-bb6d-6bb9bd380a11'::uuid AS id, ''::text AS empty"
            );
            cells_are(&conn, what, &sql, &[
                ("n", None),
                ("big", Some("12345678901234567890.123456789")),
                ("neg", Some("-0.5")),
                ("nan", Some("NaN")),
                ("f", Some("1e+300")),
                ("tz", Some("2026-12-04 18:31:49.407978+05:30")),
                ("ts", Some("2026-12-04 18:31:49.407978")),
                ("d", Some("0001-01-01")),
                ("u", Some(UNICODE)),
                ("b", Some("\\xdeadbeef")),
                ("t", Some("true")),
                ("f2", Some("false")),
                ("j", Some("{\"a\": [1, 2]}")),
                ("arr", Some("{1,NULL,3}")),
                ("iv", Some("1 day 02:03:04")),
                ("id", Some("a0eebc99-9c0b-4ef8-bb6d-6bb9bd380a11")),
                ("empty", Some("")),
            ], bad).await;
            cells_are(&conn, what, "SELECT length(repeat('x', 1000000)) AS n, length(s) FROM (SELECT repeat('é', 300000) AS s) t", &[
                ("n", Some("1000000")),
                ("len", Some("300000")),
            ], bad).await;
            let r = one(&conn, "SELECT repeat('x', 1000000) AS s", 10).await;
            if rows(&r).cell(0, 0).map(str::len) != Some(1_000_000) {
                bad.push(format!("{what}: a 1 MB text cell came back as {:?} bytes", rows(&r).cell(0, 0).map(str::len)));
            }
        }
        Engine::MySql => {
            let sql = format!(
                "SELECT NULL AS n, CAST('12345678901234567890.123456789' AS DECIMAL(38,9)) AS big, -0.5 AS neg, \
                 CAST('2026-12-04 18:31:49.407978' AS DATETIME(6)) AS dt, DATE '1000-01-01' AS d, '{UNICODE}' AS u, \
                 X'DEADBEEF' AS b, TRUE AS t, JSON_ARRAY(1, 2) AS j, CAST(18446744073709551615 AS UNSIGNED) AS bigu, \
                 TIME '-838:59:59' AS tm, '' AS blank, CAST(-128 AS SIGNED) AS neg_int, X'41' AS b_text"
            );
            cells_are(&conn, what, &sql, &[
                ("n", None),
                ("big", Some("12345678901234567890.123456789")),
                ("neg", Some("-0.5")),
                ("dt", Some("2026-12-04 18:31:49.407978")),
                ("d", Some("1000-01-01")),
                ("u", Some(UNICODE)),
                ("b", Some("0xDEADBEEF")),
                ("t", Some("1")),
                ("j", Some("[1, 2]")),
                ("bigu", Some("18446744073709551615")),
                ("tm", Some("-838:59:59")),
                ("blank", Some("")),
                ("neg_int", Some("-128")),
                // Binary whose bytes happen to be text is still binary.
                ("b_text", Some("0x41")),
            ], bad).await;
            let r = one(&conn, "SELECT REPEAT('x', 1000000) AS s", 10).await;
            if rows(&r).cell(0, 0).map(str::len) != Some(1_000_000) {
                bad.push(format!("{what}: a 1 MB text cell came back as {:?} bytes", rows(&r).cell(0, 0).map(str::len)));
            }
        }
        Engine::Oracle => {
            let sql = format!(
                "SELECT NULL AS n, 12345678901234567890.123456789 AS big, -0.5 AS neg, 1e25 AS huge, \
                 TIMESTAMP '2026-12-04 18:31:49.407978' AS ts, \
                 TO_TIMESTAMP_TZ('2026-12-04 18:31:49.407978 +05:30', 'YYYY-MM-DD HH24:MI:SS.FF TZH:TZM') AS tz, \
                 TO_TIMESTAMP_TZ('2026-12-31 23:30:00 -03:00', 'YYYY-MM-DD HH24:MI:SS TZH:TZM') AS tz_west, \
                 DATE '2026-12-04' AS d, '{UNICODE}' AS u, HEXTORAW('DEADBEEF') AS b, TO_CLOB('clob; {UNICODE}') AS c, \
                 TO_BLOB(HEXTORAW('DEADBEEF')) AS bl, '' AS empty FROM dual"
            );
            cells_are(&conn, what, &sql, &[
                ("n", None),
                ("big", Some("12345678901234567890.123456789")),
                // The driver writes numbers out in full (not SQL*Plus's
                // `-.5` / `1.0E+25`).
                ("neg", Some("-0.5")),
                ("huge", Some("10000000000000000000000000")),
                // A literal is TIMESTAMP(9): all nine digits, as SQL*Plus.
                ("ts", Some("2026-12-04 18:31:49.407978000")),
                ("tz", Some("2026-12-04 18:31:49.407978000 +05:30")),
                ("tz_west", Some("2026-12-31 23:30:00.000000000 -03:00")),
                ("d", Some("2026-12-04 00:00:00")),
                ("u", Some(UNICODE)),
                ("b", Some("DEADBEEF")),
                ("c", Some(&format!("clob; {UNICODE}"))),
                ("bl", Some("DEADBEEF")),
                // Oracle stores '' as NULL.
                ("empty", None),
            ], bad).await;
            let r = one(&conn, "SELECT RPAD(TO_CLOB('x'), 100000, 'x') AS c FROM dual", 10).await;
            if rows(&r).cell(0, 0).map(str::len) != Some(100_000) {
                bad.push(format!("{what}: a 100 kB CLOB came back as {:?}", rows(&r).cell(0, 0).map(|c| c.len())));
            }
        }
    }
    conn.close().await;
}

/// NULLs, numerics, dates and time zones, unicode, binary, JSON and large
/// text as each engine's driver turns them into cells.
#[test]
fn live_type_decoding() {
    if !enabled() {
        return;
    }
    block_on(async {
        let mut bad = Vec::new();
        type_decoding(Engine::Postgres, &mut bad).await;
        type_decoding(Engine::MySql, &mut bad).await;
        if oracle_up() {
            type_decoding(Engine::Oracle, &mut bad).await;
        }
        assert!(bad.is_empty(), "type decoding:\n{}", bad.join("\n"));
    });
}

/// The metadata reads see DDL right after it: a new table, an added
/// column, a dropped table.
async fn introspection_after_ddl(engine: Engine) {
    let conn = step("connect", Connection::open(profile(engine), ActivityLog::default())).await.expect("connect");
    let (schema, name, add) = match engine {
        Engine::Postgres => ("public", "jnana_tt_sweep", "ALTER TABLE jnana_tt_sweep ADD COLUMN added_later int"),
        Engine::MySql => ("shop", "jnana_tt_sweep", "ALTER TABLE jnana_tt_sweep ADD COLUMN added_later int"),
        Engine::Oracle => ("JNANA", "JNANA_TT_SWEEP", "ALTER TABLE jnana_tt_sweep ADD (added_later NUMBER)"),
    };
    let _ = step("drop old", conn.run_script("DROP TABLE IF EXISTS jnana_tt_sweep", 0, RunRequest::you())).await;
    let create = match engine {
        Engine::Oracle => "CREATE TABLE jnana_tt_sweep (id NUMBER PRIMARY KEY, label VARCHAR2(20) NOT NULL)",
        _ => "CREATE TABLE jnana_tt_sweep (id int PRIMARY KEY, label varchar(20) NOT NULL)",
    };
    commit_open(&conn).await;
    apply(&conn, create).await;
    let names =|cols: &[ColumnInfo]| cols.iter().map(|c| c.name.to_ascii_lowercase()).collect::<Vec<_>>();
    let objs = step("objects", objects(&conn)).await.expect("objects");
    assert!(objs.iter().any(|o| o.schema.eq_ignore_ascii_case(schema) && o.name == name), "{}: new table missing", engine.label());
    let cols = step("columns", columns(&conn, schema, name)).await.expect("columns");
    assert_eq!(names(&cols), ["id", "label"], "{}", engine.label());
    assert!(cols[0].primary_key && !cols[1].nullable, "{}: {cols:?}", engine.label());
    apply(&conn, add).await;
    let cols = step("columns after ALTER", columns(&conn, schema, name)).await.expect("columns");
    assert_eq!(names(&cols), ["id", "label", "added_later"], "{}: the added column", engine.label());
    let d = step("details after ALTER", details(&conn, schema, name, ObjectKind::Table)).await.expect("details");
    assert!(d.ddl.as_ref().is_ok_and(|s| s.to_ascii_lowercase().contains("added_later")), "{}: {:?}", engine.label(), d.ddl);
    apply(&conn, "DROP TABLE jnana_tt_sweep").await;
    let objs = step("objects after DROP", objects(&conn)).await.expect("objects");
    assert!(!objs.iter().any(|o| o.name.eq_ignore_ascii_case(name)), "{}: dropped table still listed", engine.label());
    let cols = step("columns after DROP", columns(&conn, schema, name)).await.expect("columns");
    assert!(cols.is_empty(), "{}: columns of a dropped table: {cols:?}", engine.label());
    conn.close().await;
}

#[test]
fn live_introspection_after_ddl() {
    if !enabled() {
        return;
    }
    block_on(async {
        introspection_after_ddl(Engine::Postgres).await;
        introspection_after_ddl(Engine::MySql).await;
        if oracle_up() {
            introspection_after_ddl(Engine::Oracle).await;
        }
    });
}

/// Cancel while rows are streaming (not during a sleep): the stream ends
/// soon, the result says it stopped, and the session runs the next
/// statement.
async fn cancel_mid_stream(engine: Engine) {
    let conn = step("connect", Connection::open(profile(engine), ActivityLog::default())).await.expect("connect");
    if engine == Engine::Oracle && !oracle_alter_system(&conn).await {
        eprintln!("Oracle: skipped cancel mid-stream (no ALTER SYSTEM)");
        conn.close().await;
        return;
    }
    let sql = match engine {
        Engine::Postgres => "SELECT g, repeat('x', 200) FROM generate_series(1, 20000000) g",
        // MariaDB stops a recursive CTE after max_recursive_iterations (1000
        // by default) without an error: cross-join three 1000-row sets.
        Engine::MySql => {
            "WITH RECURSIVE d(n) AS (SELECT 0 UNION ALL SELECT n + 1 FROM d WHERE n < 999) \
             SELECT a.n * 1000000 + b.n * 1000 + c.n, REPEAT('x', 200) FROM d a, d b, d c"
        }
        Engine::Oracle => "SELECT level, RPAD('x', 200, 'x') FROM dual CONNECT BY level <= 20000000",
    };
    let (tx, mut rx) = tokio::sync::mpsc::channel(64);
    let (handle, done) = conn.s1().start_streaming(sql, 20_000_000, RunRequest::you(), tx);
    // Wait for the first rows, then cancel.
    let mut seen = 0usize;
    while let Some(ev) = step("first rows", rx.recv()).await {
        if let StreamEvent::Rows { cells, .. } = ev {
            seen += cells.len();
            break;
        }
    }
    assert!(seen > 0, "{}: no rows before the cancel", engine.label());
    let started = Instant::now();
    step("cancel", handle.cancel()).await.unwrap_or_else(|e| panic!("{}: cancel failed: {e:#}", engine.label()));
    let mut summary = None;
    while let Some(ev) = tokio::time::timeout(Duration::from_secs(20), rx.recv()).await.expect("the stream ended after the cancel") {
        if let StreamEvent::Done { summary: s, .. } = ev {
            summary = Some(s);
        }
    }
    let _ = step("run done", done).await;
    drop(handle);
    assert!(started.elapsed() < Duration::from_secs(10), "{}: the cancel took {:?}", engine.label(), started.elapsed());
    let s = summary.unwrap_or_else(|| panic!("{}: no Done after the cancel", engine.label()));
    assert!(
        !matches!(s.outcome, StreamOutcome::Rows { count: 20_000_000, .. }),
        "{}: the whole result arrived: {:?}",
        engine.label(),
        s.outcome
    );
    eprintln!("{}: cancelled mid-stream: {:?} after {:?}", engine.label(), s.outcome, started.elapsed());
    let ping = match engine {
        Engine::Oracle => "SELECT 1 FROM dual",
        _ => "SELECT 1",
    };
    assert_eq!(rows(&one(&conn, ping, 10).await).row_count(), 1, "{}: usable after the cancel", engine.label());
    assert!(conn.snapshot().txn.is_none(), "{}: a read left no transaction", engine.label());
    conn.close().await;
}

#[test]
fn live_cancel_mid_stream() {
    if !enabled() {
        return;
    }
    block_on(async {
        cancel_mid_stream(Engine::Postgres).await;
        cancel_mid_stream(Engine::MySql).await;
        if oracle_up() {
            cancel_mid_stream(Engine::Oracle).await;
        }
    });
}

/// A Cancel while the rows' reader holds back, so that no fetch is on the
/// server (where behind a dispatcher nothing can cancel either): the fetch
/// loop stops itself. The run ends cancelled with the rows that came, and the
/// session and its open change stay.
#[test]
fn live_oracle_cancel_while_the_reader_holds_back() {
    if !enabled() || !oracle_up() {
        return;
    }
    block_on(async {
        let conn = step("connect", Connection::open(profile(Engine::Oracle), ActivityLog::default())).await.expect("connect");
        scratch(&conn, Engine::Oracle, "jnana_tt_held").await;
        let insert = "INSERT INTO jnana_tt_held (id, v) VALUES (3, 3)";
        step(insert, conn.run_script(insert, 0, RunRequest::you())).await.ran().expect("ran");
        let sql = "SELECT level, RPAD('x', 200, 'x') FROM dual CONNECT BY level <= 20000000";
        let (tx, mut rx) = tokio::sync::mpsc::channel(1);
        let (handle, done) = conn.s1().start_streaming(sql, 20_000_000, RunRequest::you(), tx);
        while let Some(ev) = step("first rows", rx.recv()).await {
            if matches!(ev, StreamEvent::Rows { .. }) {
                break;
            }
        }
        // Nothing is read: the loop waits to hand its rows on.
        tokio::time::sleep(Duration::from_secs(2)).await;
        step("cancel", handle.cancel()).await.unwrap_or_else(|e| panic!("cancel failed: {e:#}"));
        let mut ended = None;
        while let Some(ev) = step("the stream ends", rx.recv()).await {
            if let StreamEvent::Done { summary, .. } = ev {
                ended = Some(summary);
            }
        }
        let _ = step("run done", done).await;
        drop(handle);
        let ended = ended.expect("a Done");
        // Jnana's own cancel, typed and in its own words: no server's error.
        assert_eq!(ended.error_kind, Some(jnana_db::ErrorKind::Cancelled), "{:?}", ended.outcome);
        assert!(
            matches!(&ended.outcome, StreamOutcome::Error(e) if e.starts_with("Cancelled after ") && e.ends_with("The server had nothing running.") && !e.contains("ORA-")),
            "{:?}",
            ended.outcome
        );
        assert_eq!(count(&conn, "SELECT COUNT(*) FROM jnana_tt_held").await, "3", "the open change stays");
        let t = conn.snapshot().txn.expect("the transaction stays");
        step("rollback", conn.rollback(t.id)).await.expect("rollback");
        apply(&conn, "DROP TABLE jnana_tt_held").await;
        conn.close().await;
    });
}

/// Every write waits for COMMIT, with no BEGIN typed, the user's or an
/// agent's: visible in the session, invisible to another one until COMMIT,
/// gone after ROLLBACK, kept after COMMIT; the session's transaction
/// follows each step.
async fn uncommitted_state(engine: Engine) {
    let a = step("connect a", Connection::open(profile(engine), ActivityLog::default())).await.expect("connect");
    let b = step("connect b", Connection::open(profile(engine), ActivityLog::default())).await.expect("connect");
    scratch(&a, engine, "jnana_tt_txn").await;
    let insert = "INSERT INTO jnana_tt_txn (id, v) VALUES (3, 3)";
    let n = "SELECT COUNT(*) FROM jnana_tt_txn";
    // An agent's run carries its note; the gate holds it the same way.
    let agent = jnana_db::AgentNote { name: "live agent".into(), ..Default::default() };
    for (who, agent) in [("the user", None), ("an agent's allowed write", Some(agent))] {
        let what = format!("{}, {who}", engine.label());
        let run = async || {
            let req = RunRequest::of(agent.clone().map_or(jnana_db::Who::You, |note| jnana_db::Who::Agent(Some(note))));
            step(insert, a.run_script(insert, 0, req)).await.ran().expect("ran");
        };
        run().await;
        let t = a.snapshot().txn.unwrap_or_else(|| panic!("{what}: no transaction after the insert"));
        assert_eq!(count(&a, n).await, "3", "{what}: own write visible");
        assert_eq!(count(&b, n).await, "2", "{what}: uncommitted write hidden from others");
        step("rollback", a.rollback(t.id)).await.expect("rollback");
        assert!(a.snapshot().txn.is_none(), "{what}");
        assert_eq!(count(&b, n).await, "2", "{what}: gone after ROLLBACK");
        run().await;
        let t = a.snapshot().txn.expect("transaction");
        assert_eq!(count(&b, n).await, "2", "{what}: not visible before COMMIT");
        step("commit", a.commit(t.id)).await.expect("commit");
        assert!(a.snapshot().txn.is_none(), "{what}");
        assert_eq!(count(&b, n).await, "3", "{what}: visible after COMMIT");
        apply(&a, "DELETE FROM jnana_tt_txn WHERE id = 3").await;
    }
    apply(&a, "DROP TABLE jnana_tt_txn").await;
    a.close().await;
    b.close().await;
}

#[test]
fn live_uncommitted_state() {
    if !enabled() {
        return;
    }
    block_on(async {
        uncommitted_state(Engine::Postgres).await;
        uncommitted_state(Engine::MySql).await;
        if oracle_up() {
            uncommitted_state(Engine::Oracle).await;
        }
    });
}

/// QA D4: a streamed script's summaries carry what the server said about
/// each statement, and only about that one: the first statement says
/// nothing, the second raises a notice, a warning or a line of output.
async fn notices_per_statement(engine: Engine) {
    let conn = step("connect", Connection::open(profile(engine), ActivityLog::default())).await.expect("connect");
    let (script, severity, says) = match engine {
        Engine::Postgres => ("SELECT 1;\nDO $$ BEGIN RAISE NOTICE 'jnana second'; END $$", "NOTICE", "jnana second"),
        Engine::MySql => ("SELECT 1;\nSELECT CAST('x' AS SIGNED)", "Warning", "(Code 1292)"),
        Engine::Oracle => (
            "BEGIN DBMS_OUTPUT.ENABLE(NULL); END;\n/\nBEGIN DBMS_OUTPUT.PUT_LINE('jnana second'); END;\n/",
            "OUTPUT",
            "jnana second",
        ),
    };
    let (tx, mut rx) = tokio::sync::mpsc::channel(64);
    let (handle, done) = conn.s1().start_streaming(script, 10, RunRequest::you(), tx);
    let mut summaries = Vec::new();
    while let Some(ev) = step("events", rx.recv()).await {
        if let StreamEvent::Done { summary, .. } = ev {
            summaries.push(summary);
        }
    }
    let _ = step("run done", done).await;
    drop(handle);
    let what = engine.label();
    assert_eq!(summaries.len(), 2, "{what}: {summaries:?}");
    assert!(summaries[0].notices.is_empty(), "{what}: the first said nothing: {:?}", summaries[0].notices);
    assert!(
        summaries[1].notices.iter().any(|n| n.severity == severity && n.message.contains(says)),
        "{what}: the second's {severity}: {:?}",
        summaries[1].notices
    );
    if let Some(t) = conn.snapshot().txn {
        step("rollback", conn.rollback(t.id)).await.expect("rollback");
    }
    conn.close().await;
}

#[test]
fn live_notices_per_statement() {
    if !enabled() {
        return;
    }
    block_on(async {
        notices_per_statement(Engine::Postgres).await;
        notices_per_statement(Engine::MySql).await;
        if oracle_up() {
            notices_per_statement(Engine::Oracle).await;
        }
    });
}

/// Oracle query tabs: DBMS_OUTPUT is on from the open (logged as Internal),
/// so a block's PUT_LINE comes back without an ENABLE; a plain SELECT skips
/// the read; the user's DISABLE wins, also across a reconnect.
#[test]
fn live_oracle_tab_dbms_output() {
    if !enabled() || !oracle_up() {
        return;
    }
    block_on(async {
        let log = ActivityLog::default();
        let conn = step("connect", Connection::open(profile(Engine::Oracle), log.clone())).await.expect("connect");
        let sqls = |log: &ActivityLog| -> Vec<(String, Result<String, String>)> {
            log.read(0, usize::MAX).entries.into_iter().map(|e| (e.sql, e.status)).collect()
        };
        let enabled = sqls(&log);
        assert!(
            enabled.iter().any(|(s, st)| s.contains("DBMS_OUTPUT.ENABLE(NULL)") && st.is_ok()),
            "ENABLE logged at open: {enabled:?}"
        );
        let run = |sql: &'static str| {
            let conn = conn.clone();
            async move {
                let (tx, mut rx) = tokio::sync::mpsc::channel(64);
                let (handle, done) = conn.s1().start_streaming(sql, 10, RunRequest::you(), tx);
                let mut summaries = Vec::new();
                while let Some(ev) = step("events", rx.recv()).await {
                    if let StreamEvent::Done { summary, .. } = ev {
                        summaries.push(summary);
                    }
                }
                let _ = step("run done", done).await;
                drop(handle);
                summaries
            }
        };
        let output = |s: &Vec<jnana_db::StreamSummary>| -> Vec<String> {
            s.iter().flat_map(|s| s.notices.iter()).filter(|n| n.severity == "OUTPUT").map(|n| n.message.clone()).collect()
        };
        let reads = |log: &ActivityLog| log.read(0, usize::MAX).entries.iter().filter(|e| e.sql == "-- read DBMS_OUTPUT").count();

        let s = run("BEGIN DBMS_OUTPUT.PUT_LINE('jnana tab'); END;").await;
        assert_eq!(output(&s), ["jnana tab"], "{s:?}");

        let before = reads(&log);
        let s = run("SELECT 1 FROM dual").await;
        assert!(output(&s).is_empty(), "{s:?}");
        assert_eq!(reads(&log), before, "a plain SELECT skips the DBMS_OUTPUT read");

        let s = run("BEGIN DBMS_OUTPUT.DISABLE; END;\n/\nBEGIN DBMS_OUTPUT.PUT_LINE('off'); END;\n/").await;
        assert!(output(&s).is_empty(), "DISABLE wins: {s:?}");
        step("reconnect", conn.s1().reconnect_staged(|_, _| {})).await.expect("reconnect");
        let s = run("BEGIN DBMS_OUTPUT.PUT_LINE('still off'); END;").await;
        assert!(output(&s).is_empty(), "DISABLE wins after a reconnect: {s:?}");

        let s = run("BEGIN DBMS_OUTPUT.ENABLE(NULL); END;\n/\nBEGIN DBMS_OUTPUT.PUT_LINE('back on'); END;\n/").await;
        assert_eq!(output(&s), ["back on"], "{s:?}");
        conn.close().await;
    });
}

/// The user's own savepoint inside an open transaction. Write A, open the
/// savepoint, write B, roll back to it: A is still there (in the same
/// transaction, which stays open) and B is gone, and the session's counts
/// follow. Each statement is sent one at a time.
async fn user_savepoint(engine: Engine) {
    let open = "SAVEPOINT sp_user".to_string();
    let undo = "ROLLBACK TO SAVEPOINT sp_user".to_string();
    // Oracle has no RELEASE.
    let release: Option<String> = (engine != Engine::Oracle).then(|| "RELEASE SAVEPOINT sp_user".to_string());
    let what = engine.label();
    let admin = step("connect", Connection::open(profile(engine), ActivityLog::default())).await.expect("connect");
    scratch(&admin, engine, "jnana_sp").await;
    let conn = step("connect", Connection::open(profile(engine), ActivityLog::default())).await.expect("connect");
    let count_of = |id: u32| format!("SELECT count(*) FROM jnana_sp WHERE id = {id}");

    // The outer transaction and its write A (Oracle opens it with the DML).
    if engine != Engine::Oracle {
        one(&conn, if engine == Engine::MySql { "START TRANSACTION" } else { "BEGIN" }, 0).await;
    }
    assert_eq!(affected(&one(&conn, "INSERT INTO jnana_sp (id, v) VALUES (10, 10)", 0).await), 1, "{what}: A");
    assert!(conn.in_transaction(), "{what}: the write opened the transaction");
    let outer = open_txn(&conn);
    // The session's own counts of the open transaction: (writes, rows changed).
    let counts = |c: &Connection| c.snapshot().txn.map(|t| (t.writes.len(), t.rows_changed)).expect("a transaction is open");
    assert_eq!(counts(&conn), (1, 1), "{what}: A counted");

    // Savepoint, B, back to the savepoint.
    one(&conn, &open, 0).await;
    assert_eq!(affected(&one(&conn, "INSERT INTO jnana_sp (id, v) VALUES (11, 11)", 0).await), 1, "{what}: B");
    assert_eq!(affected(&one(&conn, "UPDATE jnana_sp SET v = -1 WHERE id IN (1, 10)", 0).await), 2, "{what}: B updates");
    assert_eq!(count(&conn, &count_of(11)).await, "1", "{what}: B is visible before the undo");
    assert_eq!(counts(&conn), (3, 4), "{what}: B counted while it lasts");
    one(&conn, &undo, 0).await;
    if let Some(release) = &release {
        one(&conn, release, 0).await;
    }

    // A is still there, B and its update are gone, the transaction is open.
    assert_eq!(open_txn(&conn), outer, "{what}: the same transaction stays open");
    assert_eq!(counts(&conn), (1, 1), "{what}: the session counts only A after the rollback-to");
    assert_eq!(count(&conn, &count_of(10)).await, "1", "{what}: A survives");
    assert_eq!(count(&conn, &count_of(11)).await, "0", "{what}: B is gone");
    assert_eq!(count(&conn, "SELECT count(*) FROM jnana_sp WHERE v = -1").await, "0", "{what}: B's update is gone");
    assert_eq!(count(&admin, &count_of(10)).await, "0", "{what}: A is not committed yet");

    // A second savepoint of the same name works (nothing lingers in the way).
    one(&conn, &open, 0).await;
    one(&conn, "DELETE FROM jnana_sp WHERE id = 10", 0).await;
    one(&conn, &undo, 0).await;
    if let Some(release) = &release {
        one(&conn, release, 0).await;
    }
    assert_eq!(count(&conn, &count_of(10)).await, "1", "{what}: A survives a second rollback-to");
    assert_eq!(counts(&conn), (1, 1), "{what}: the second rollback-to did not count");

    // PostgreSQL's DDL is transactional: a table created under the savepoint
    // goes with it. (On MySQL and Oracle it would commit A.)
    if engine == Engine::Postgres {
        assert!(!jnana_db::commits_implicitly("CREATE TABLE jnana_sp_ddl (id int)", engine));
        one(&conn, &open, 0).await;
        one(&conn, "CREATE TABLE jnana_sp_ddl (id int)", 0).await;
        one(&conn, &undo, 0).await;
        one(&conn, "RELEASE SAVEPOINT sp_user", 0).await;
        assert_eq!(count(&conn, "SELECT count(*) FROM pg_tables WHERE tablename = 'jnana_sp_ddl'").await, "0", "{what}: DDL undone");
        assert_eq!(count(&conn, &count_of(10)).await, "1", "{what}: A survives the DDL rollback-to");
        assert_eq!(counts(&conn), (1, 1), "{what}: the DDL rollback-to did not count");
    } else {
        assert!(jnana_db::commits_implicitly("CREATE TABLE jnana_sp_ddl (id int)", engine), "{what}: DDL commits here");
    }

    // A failed statement under the savepoint: the rollback-to recovers the
    // transaction (PostgreSQL marks it aborted until then).
    one(&conn, &open, 0).await;
    let r = one(&conn, "INSERT INTO jnana_sp (id, v) VALUES (1, 1)", 0).await;
    assert!(!error(&r).is_empty(), "{what}: the duplicate key fails");
    one(&conn, &undo, 0).await;
    if let Some(release) = &release {
        one(&conn, release, 0).await;
    }
    assert_eq!(count(&conn, &count_of(10)).await, "1", "{what}: A survives a failed statement");
    assert_eq!(counts(&conn), (1, 1), "{what}: the failed statement did not count");

    if let Some(t) = conn.snapshot().txn {
        step("rollback", conn.rollback(t.id)).await.expect("rollback");
    }
    step("close", conn.close()).await;
    apply(&admin, "DROP TABLE jnana_sp").await;
    step("close", admin.close()).await;
}

#[test]
fn live_user_savepoint() {
    if !enabled() {
        return;
    }
    block_on(async {
        user_savepoint(Engine::Postgres).await;
        user_savepoint(Engine::MySql).await;
        if oracle_up() {
            user_savepoint(Engine::Oracle).await;
        }
    });
}

/// The open transaction as the session shows it: (writes counted, uncounted).
fn txn_shown(conn: &Connection) -> Option<(usize, bool)> {
    conn.snapshot().txn.map(|t| (t.writes.len(), t.uncounted()))
}

/// Phase 14n (E15): the transaction state comes from the server. Writes
/// made through dynamic SQL show an open transaction; a raw `commit;` shows
/// it closed.
async fn server_txn_state(engine: Engine) {
    let what = engine.label();
    let admin = step("connect", Connection::open(profile(engine), ActivityLog::default())).await.expect("connect");
    scratch(&admin, engine, "jnana_srv").await;
    let conn = step("connect", Connection::open(profile(engine), ActivityLog::default())).await.expect("connect");
    let rows_of = |id: u32| format!("SELECT count(*) FROM jnana_srv WHERE id = {id}");

    match engine {
        Engine::Postgres => {
            apply(&admin, "CREATE OR REPLACE FUNCTION jnana_srv_f() RETURNS int LANGUAGE plpgsql AS 'BEGIN EXECUTE ''INSERT INTO jnana_srv (id, v) VALUES (20, 20)''; RETURN 1; END'").await;
            // A function behind a SELECT wrote: open, writes not counted.
            one(&conn, "BEGIN", 0).await;
            assert_eq!(txn_shown(&conn), Some((0, false)), "{what}: BEGIN, nothing written");
            one(&conn, "SELECT jnana_srv_f()", 0).await;
            assert_eq!(txn_shown(&conn), Some((0, true)), "{what}: the function's write is not counted");
            // A DO block with EXECUTE: counted as itself.
            one(&conn, "DO 'BEGIN EXECUTE ''INSERT INTO jnana_srv (id, v) VALUES (21, 21)''; END'", 0).await;
            assert!(txn_shown(&conn).is_some_and(|(_, uncounted)| uncounted), "{what}: still open, still not counted");
            assert_eq!(count(&admin, &rows_of(20)).await, "0", "{what}: not committed yet");
            one(&conn, "commit;", 0).await;
            assert_eq!(txn_shown(&conn), None, "{what}: a raw commit; closes it");
            assert_eq!(count(&admin, &rows_of(21)).await, "1", "{what}: committed");
            // Outside BEGIN, the same SELECT runs read-only: it is refused,
            // says how to run it, and leaves nothing open.
            apply(&admin, "DELETE FROM jnana_srv WHERE id = 20").await;
            let r = one(&conn, "SELECT jnana_srv_f()", 0).await;
            assert!(error(&r).contains(jnana_db::gate::READ_ONLY_READ_HINT), "{r:?}");
            assert_eq!(txn_shown(&conn), None, "{what}: nothing open");
            assert_eq!(count(&admin, &rows_of(20)).await, "0", "{what}: nothing written");
            // A rollback to a savepoint takes the counts back to none, and
            // the server keeps its transaction id: a function that writes
            // after it is still never told as "0 writes".
            one(&conn, "BEGIN", 0).await;
            one(&conn, "SAVEPOINT s", 0).await;
            one(&conn, "INSERT INTO jnana_srv (id, v) VALUES (30, 30)", 0).await;
            one(&conn, "ROLLBACK TO SAVEPOINT s", 0).await;
            assert_eq!(txn_shown(&conn), Some((0, false)), "{what}: all of it undone");
            one(&conn, "SELECT jnana_srv_f()", 0).await;
            assert_eq!(txn_shown(&conn), Some((0, true)), "{what}: the function's write is not known to be none");
            one(&conn, "rollback;", 0).await;
            apply(&admin, "DROP FUNCTION jnana_srv_f()").await;
        }
        Engine::MySql => {
            // A prepared statement's write, in a transaction.
            one(&conn, "START TRANSACTION", 0).await;
            one(&conn, "PREPARE jnana_srv_s FROM 'INSERT INTO jnana_srv (id, v) VALUES (20, 20)'", 0).await;
            one(&conn, "EXECUTE jnana_srv_s", 0).await;
            assert!(txn_shown(&conn).is_some(), "{what}: the prepared write is open");
            assert_eq!(count(&admin, &rows_of(20)).await, "0", "{what}: not committed yet");
            one(&conn, "commit;", 0).await;
            assert_eq!(txn_shown(&conn), None, "{what}: a raw commit; closes it");
            assert_eq!(count(&admin, &rows_of(20)).await, "1", "{what}: committed");
            apply(&conn, "DEALLOCATE PREPARE jnana_srv_s").await;
            // A function behind a SELECT wrote: open, not counted. Creating a
            // writing function may need log_bin_trust_function_creators.
            let _ = step("drop old", admin.run_script("DROP FUNCTION IF EXISTS jnana_srv_f", 0, RunRequest::you())).await;
            let made = step("function", admin.run_script(
                "CREATE FUNCTION jnana_srv_f() RETURNS int MODIFIES SQL DATA NOT DETERMINISTIC BEGIN INSERT INTO jnana_srv (id, v) VALUES (22, 22); RETURN 1; END",
                0,
                RunRequest::you(),
            ))
            .await;
            let made = matches!(&made, Gated::Ran(r) if r.iter().all(|r| !matches!(r.outcome, Outcome::Error(_))));
            // The server check is MariaDB's @@in_transaction (no privilege
            // needed): it says open or closed, not whether it wrote, so the
            // function's write is open but not flagged as uncounted.
            if made {
                one(&conn, "START TRANSACTION", 0).await;
                one(&conn, "SELECT jnana_srv_f()", 0).await;
                assert_eq!(txn_shown(&conn), Some((0, false)), "{what}: open; the write is not visible to the check");
                one(&conn, "commit;", 0).await;
                assert_eq!(txn_shown(&conn), None, "{what}: closed");
            } else {
                eprintln!("{what}: skipped the writing-function part");
            }
            if made {
                apply(&admin, "DROP FUNCTION IF EXISTS jnana_srv_f").await;
            }
        }
        Engine::Oracle => {
            // E15: a block writes through EXECUTE IMMEDIATE.
            one(&conn, "BEGIN EXECUTE IMMEDIATE 'INSERT INTO jnana_srv (id, v) VALUES (20, 20)'; END;", 0).await;
            assert!(txn_shown(&conn).is_some(), "{what}: the block's dynamic write is open");
            assert_eq!(count(&admin, &rows_of(20)).await, "0", "{what}: not committed yet");
            one(&conn, "commit;", 0).await;
            assert_eq!(txn_shown(&conn), None, "{what}: a raw commit; closes it");
            assert_eq!(count(&admin, &rows_of(20)).await, "1", "{what}: committed");
            // A COMMIT the parser cannot read (inside a block): the server
            // says closed.
            one(&conn, "BEGIN EXECUTE IMMEDIATE 'INSERT INTO jnana_srv (id, v) VALUES (21, 21)'; END;", 0).await;
            assert!(txn_shown(&conn).is_some(), "{what}: open again");
            one(&conn, "BEGIN COMMIT; END;", 0).await;
            assert_eq!(txn_shown(&conn), None, "{what}: committed inside a block");
            assert_eq!(count(&admin, &rows_of(21)).await, "1", "{what}: committed");
            // A block that writes nothing opens nothing.
            one(&conn, "BEGIN NULL; END;", 0).await;
            assert_eq!(txn_shown(&conn), None, "{what}: a read-only block");
        }
    }

    if let Some(t) = conn.snapshot().txn {
        step("rollback", conn.rollback(t.id)).await.expect("rollback");
    }
    step("close", conn.close()).await;
    apply(&admin, "DROP TABLE jnana_srv").await;
    step("close", admin.close()).await;
}

#[test]
fn live_server_txn_state() {
    if !enabled() {
        return;
    }
    block_on(async {
        server_txn_state(Engine::Postgres).await;
        server_txn_state(Engine::MySql).await;
        if oracle_up() {
            server_txn_state(Engine::Oracle).await;
        }
    });
}

/// Phase 14f: the catalog in one call. Every column of the seed schema in
/// one query, in the same order as the per-table read; every foreign key,
/// a two-column key in key order (not name order) with its delete rule.
async fn catalog_in_one_call(engine: Engine) {
    let what = engine.label();
    let conn = step("connect", Connection::open(profile(engine), ActivityLog::default())).await.expect("connect");
    let (schema, table) = match engine {
        Engine::Postgres => ("public", "customers"),
        Engine::MySql => ("shop", "customers"),
        Engine::Oracle => ("JNANA", "CUSTOMERS"),
    };
    let up = |s: &str| if engine == Engine::Oracle { s.to_ascii_uppercase() } else { s.to_string() };
    for ddl in ["DROP TABLE IF EXISTS jnana_fk_child", "DROP TABLE IF EXISTS jnana_fk_parent"] {
        let _ = step("drop old", conn.run_script(ddl, 0, RunRequest::you())).await;
    }
    let int = if engine == Engine::Oracle { "NUMBER" } else { "int" };
    one(&conn, &format!("CREATE TABLE jnana_fk_parent (a {int}, b {int}, PRIMARY KEY (a, b))"), 0).await;
    one(
        &conn,
        &format!(
            "CREATE TABLE jnana_fk_child (id {int} PRIMARY KEY, z_first {int}, a_second {int},
  CONSTRAINT jnana_fk_two FOREIGN KEY (z_first, a_second) REFERENCES jnana_fk_parent (a, b) ON DELETE CASCADE)"
        ),
        0,
    )
    .await;
    if let Some(t) = conn.snapshot().txn {
        step("commit", conn.commit(t.id)).await.expect("commit");
    }

    // Columns: the seed table's, in the per-table order, with key marks.
    let all = step("all_columns", conn.all_columns(Some(schema), MetaRequest::soon())).await.expect("all columns");
    assert!(all.iter().all(|(s, _, _)| s == schema), "{what}: only {schema}");
    let mine: Vec<&ColumnInfo> = all.iter().filter(|(_, t, _)| t == table).map(|(_, _, c)| c).collect();
    let per_table = columns(&conn, schema, table).await.expect("columns");
    assert_eq!(
        mine.iter().map(|c| (c.name.as_str(), c.data_type.as_str(), c.primary_key)).collect::<Vec<_>>(),
        per_table.iter().map(|c| (c.name.as_str(), c.data_type.as_str(), c.primary_key)).collect::<Vec<_>>(),
        "{what}: same columns, same order"
    );
    let child: Vec<&str> = all.iter().filter(|(_, t, _)| *t == up("jnana_fk_child")).map(|(_, _, c)| c.name.as_str()).collect();
    assert_eq!(child, [up("id"), up("z_first"), up("a_second")], "{what}: ordinal order");
    // Every schema: the same table is there, and no system schema.
    let every = step("all_columns", conn.all_columns(None, MetaRequest::soon())).await.expect("all columns");
    assert!(every.iter().any(|(s, t, _)| s == schema && t == table), "{what}");
    let system: &[&str] = match engine {
        Engine::Postgres => &["pg_catalog", "information_schema"],
        Engine::MySql => &["mysql", "information_schema", "performance_schema", "sys"],
        Engine::Oracle => &["SYS", "SYSTEM"],
    };
    assert!(!every.iter().any(|(s, _, _)| system.contains(&s.as_str())), "{what}: no system schema");

    // Foreign keys: the two-column key in key order, CASCADE.
    let keys = step("foreign_keys", conn.foreign_keys(Some(schema), MetaRequest::soon())).await.expect("foreign keys");
    let two = keys.iter().find(|k| k.from.1 == up("jnana_fk_child")).unwrap_or_else(|| panic!("{what}: {keys:?}"));
    assert_eq!(two.name, up("jnana_fk_two"));
    assert_eq!(two.from, (schema.to_string(), up("jnana_fk_child")));
    assert_eq!(two.from_cols, [up("z_first"), up("a_second")]);
    assert_eq!(two.to, (schema.to_string(), up("jnana_fk_parent")));
    assert_eq!(two.to_cols, [up("a"), up("b")]);
    assert_eq!(two.on_delete.as_deref(), Some("CASCADE"));
    // The seed's own keys (PostgreSQL and MySQL: orders -> customers).
    if engine != Engine::Oracle {
        assert!(
            keys.iter().any(|k| k.from.1 == "orders" && k.to.1 == "customers" && k.from_cols == ["customer_id"] && k.to_cols == ["id"]),
            "{what}: {keys:?}"
        );
    }
    let every = step("foreign_keys", conn.foreign_keys(None, MetaRequest::soon())).await.expect("foreign keys");
    assert!(every.iter().any(|k| k.name == two.name && k.from == two.from), "{what}");

    apply(&conn, "DROP TABLE jnana_fk_child").await;
    apply(&conn, "DROP TABLE jnana_fk_parent").await;
    step("close", conn.close()).await;
}

#[test]
fn live_catalog_in_one_call() {
    if !enabled() {
        return;
    }
    block_on(async {
        catalog_in_one_call(Engine::Postgres).await;
        catalog_in_one_call(Engine::MySql).await;
        if oracle_up() {
            catalog_in_one_call(Engine::Oracle).await;
        }
    });
}

/// Exploratory findings 1-3 (phase 14): a PostgreSQL block a failed
/// statement aborted says so, and its COMMIT is the server's rollback; a
/// ROLLBACK with nothing open ends nothing; errors come in parts.
#[test]
fn live_postgres_aborted_block_and_error_parts() {
    if !enabled() {
        return;
    }
    block_on(async {
        let engine = Engine::Postgres;
        let conn = step("connect", Connection::open(profile(engine), ActivityLog::default())).await.expect("connect");
        let mut events = conn.s1_events();
        apply(&conn, "CREATE TEMP TABLE jnana_err (id int PRIMARY KEY, note text)").await;
        apply(&conn, "INSERT INTO jnana_err VALUES (1, 'a')").await;

        // 1. Aborted: the error, then everything refused with 25P02.
        one(&conn, "BEGIN", 0).await;
        let r = one(&conn, "UPDATE jnana_err SET note = 'b' WHERE id = 1", 0).await;
        assert_eq!(affected(&r), 1);
        let r = one(&conn, "SELECT 1 / 0", 0).await;
        let e = r.db_error(engine).expect("an error");
        assert_eq!((e.sqlstate.as_deref(), e.message.as_str()), (Some("22012"), "division by zero"), "{e:?}");
        let t = conn.snapshot().txn.expect("still open");
        assert!(t.aborted(), "the block is aborted");
        assert_eq!(t.writes.len(), 1);
        let r = one(&conn, "SELECT 1", 0).await;
        assert_eq!(r.db_error(engine).and_then(|e| e.sqlstate).as_deref(), Some("25P02"), "{}", error(&r));
        assert!(conn.snapshot().txn.expect("open").aborted());
        drain(&mut events);
        // COMMIT there rolls back: reported as the server's rollback.
        one(&conn, "COMMIT", 0).await;
        assert!(conn.snapshot().txn.is_none());
        let seen = typed(&drain(&mut events));
        assert!(
            seen.iter().any(|e| matches!(e, SessionEvent::TxnRolledBack { txn, cause: RollbackCause::Server, .. } if *txn == t.id)),
            "{seen:?}"
        );
        assert_eq!(count(&conn, "SELECT note FROM jnana_err WHERE id = 1").await, "a", "the update was rolled back");

        // ROLLBACK TO SAVEPOINT ends the abort.
        one(&conn, "BEGIN", 0).await;
        one(&conn, "SAVEPOINT s", 0).await;
        one(&conn, "SELECT nope FROM jnana_err", 0).await;
        assert!(conn.snapshot().txn.expect("open").aborted());
        one(&conn, "ROLLBACK TO SAVEPOINT s", 0).await;
        assert!(!conn.snapshot().txn.expect("open").aborted());
        one(&conn, "ROLLBACK", 0).await;

        // 2. ROLLBACK with no transaction open: no transaction event.
        drain(&mut events);
        one(&conn, "ROLLBACK", 0).await;
        let seen = typed(&drain(&mut events));
        assert!(
            !seen.iter().any(|e| matches!(e, SessionEvent::TxnRolledBack { .. } | SessionEvent::TxnCommitted(_))),
            "{seen:?}"
        );

        // 3. SQLSTATE, DETAIL and HINT in parts.
        let r = one(&conn, "INSERT INTO jnana_err VALUES (1, 'dup')", 0).await;
        let e = r.db_error(engine).expect("an error");
        assert_eq!(e.sqlstate.as_deref(), Some("23505"), "{e:?}");
        assert_eq!(e.detail.as_deref(), Some("Key (id)=(1) already exists."), "{e:?}");
        let r = one(&conn, "SELECT notes FROM jnana_err", 0).await;
        let e = r.db_error(engine).expect("an error");
        assert_eq!(e.sqlstate.as_deref(), Some("42703"), "{e:?}");
        assert!(e.hint.as_deref().is_some_and(|h| h.contains("note")), "{e:?}");
        // The server's position: a 0-based character offset of `notes`.
        assert_eq!(e.position, Some(7), "{e:?}");
        assert!(!e.hint.as_deref().unwrap_or_default().contains("POSITION"), "{e:?}");
        let r = one(&conn, "SELECT * FROM jnana_no_such_table", 0).await;
        assert_eq!(r.db_error(engine).and_then(|e| e.sqlstate).as_deref(), Some("42P01"));
        assert_eq!(r.db_error(engine).and_then(|e| e.position), Some(14));
        // A syntax error at the end: where no name in the message points.
        let r = one(&conn, "SELECT 1 FROM jnana_err WHERE (", 0).await;
        assert_eq!(r.db_error(engine).and_then(|e| e.position), Some(31), "{r:?}");
        assert!(one(&conn, "SELECT 1", 0).await.db_error(engine).is_none());
        step("close", conn.close()).await;

        // MySQL: the error number and SQLSTATE.
        let my = step("connect", Connection::open(profile(Engine::MySql), ActivityLog::default())).await.expect("connect");
        let r = one(&my, "SELECT * FROM jnana_no_such_table", 0).await;
        let e = r.db_error(Engine::MySql).expect("an error");
        assert_eq!((e.code.as_deref(), e.sqlstate.as_deref()), (Some("1146"), Some("42S02")), "{e:?}");
        step("close", my.close()).await;

        // Oracle: ORA-nnnnn.
        if oracle_up() {
            let ora = step("connect", Connection::open(profile(Engine::Oracle), ActivityLog::default())).await.expect("connect");
            let r = one(&ora, "SELECT * FROM jnana_no_such_table", 0).await;
            let e = r.db_error(Engine::Oracle).expect("an error");
            assert_eq!(e.code.as_deref(), Some("ORA-00942"), "{e:?}");
            step("close", ora.close()).await;
        }
    });
}

/// "Who blocks this session": one connection holds a row lock in an open
/// transaction, another updates the same row and waits; asked from the
/// waiter's connection (its control lane), the answer names the holder.
/// `Unknown` (no privilege on InnoDB's tables or `v$session`) is printed
/// and allowed on MySQL and Oracle; PostgreSQL must answer.
async fn names_the_blocker(engine: Engine) {
    let table = "jnana_lockwait";
    let holder = step("connect", Connection::open(profile(engine), ActivityLog::default())).await.expect("connect");
    let waiter = step("connect", Connection::open(profile(engine), ActivityLog::default())).await.expect("connect");
    let drop_old = if engine == Engine::Oracle { format!("DROP TABLE {table}") } else { format!("DROP TABLE IF EXISTS {table}") };
    script(&holder, &drop_old, 0).await; // Oracle: an error when it isn't there.
    commit_open(&holder).await;
    apply(&holder, &format!("CREATE TABLE {table} (id INT PRIMARY KEY, v INT)")).await;
    apply(&holder, &format!("INSERT INTO {table} (id, v) VALUES (1, 0)")).await;
    // Not waiting on anything yet.
    let w = waiter.s1();
    let before = step("blockers", waiter.blocked_by(&w)).await;
    assert!(matches!(before.ids_or_note(engine).as_deref(), None | Some([])), "{}: {before:?}", engine.label());

    // The holder's open transaction locks the row.
    holder.s1().set_manual_commit(true);
    one(&holder, &format!("UPDATE {table} SET v = 1 WHERE id = 1"), 0).await;
    let txn = open_txn(&holder);
    let holder_id = holder.s1().server_session_id().expect("the holder's server id");

    // The waiter's update blocks on it.
    let (handle, done) = w.start_script(&format!("UPDATE {table} SET v = 2 WHERE id = 1"), 0, RunRequest::you());
    let deadline = Instant::now() + Duration::from_secs(10);
    let seen = loop {
        tokio::time::sleep(Duration::from_millis(300)).await;
        let b = step("blockers", waiter.blocked_by(&w)).await;
        if b != jnana_db::BlockedBy::NotBlocked || Instant::now() > deadline {
            break b;
        }
    };
    match seen.ids_or_note(engine) {
        Some(ids) => assert_eq!(ids, [holder_id], "{}: {seen:?}", engine.label()),
        None => eprintln!("note: {} couldn't say who blocks: {seen:?}", engine.label()),
    }

    // Rolled back: the waiter's update runs, and nothing blocks it now.
    step("rollback", holder.rollback(txn)).await.expect("rollback");
    let ran = step("waiter's update", done).await.expect("the run ran");
    assert!(matches!(ran, Gated::Ran(_) | Gated::NeedsConfirmation(_)), "{ran:?}");
    drop(handle);
    // MariaDB/MySQL 5.7 serve InnoDB's lock tables from a cache refreshed
    // at most every 100 ms: a read right after the previous one can still
    // show the released lock. Ask again until it clears (2 s at most).
    let deadline = Instant::now() + Duration::from_secs(2);
    let after = loop {
        let b = step("blockers", waiter.blocked_by(&w)).await;
        if matches!(b.ids_or_note(engine).as_deref(), None | Some([])) || Instant::now() > deadline {
            break b;
        }
        tokio::time::sleep(Duration::from_millis(150)).await;
    };
    assert!(matches!(after.ids_or_note(engine).as_deref(), None | Some([])), "{}: {after:?}", engine.label());
    if let Some(t) = waiter.snapshot().txn {
        let _ = step("rollback", waiter.rollback(t.id)).await;
    }
    holder.s1().set_manual_commit(false);
    apply(&holder, &format!("DROP TABLE {table}")).await;
    step("close", holder.close()).await;
    step("close", waiter.close()).await;
}

trait IdsOrNote {
    /// The ids (empty when not blocked); `None` for `Unknown`, allowed on
    /// MySQL and Oracle only.
    fn ids_or_note(&self, engine: Engine) -> Option<Vec<i64>>;
}

impl IdsOrNote for jnana_db::BlockedBy {
    fn ids_or_note(&self, engine: Engine) -> Option<Vec<i64>> {
        match self {
            jnana_db::BlockedBy::Ids(ids) => Some(ids.clone()),
            jnana_db::BlockedBy::NotBlocked | jnana_db::BlockedBy::Waiting => Some(Vec::new()),
            jnana_db::BlockedBy::Unknown(why) => {
                assert_ne!(engine, Engine::Postgres, "PostgreSQL always answers: {why}");
                eprintln!("note: {} can't say who blocks ({why}); for MySQL/MariaDB run dev/seed_mysql_process.sql", engine.label());
                None
            }
        }
    }
}

// ---------------------------------------------------------------------------
// Values and result sets that came back wrong or not at all
// ---------------------------------------------------------------------------

async fn connected(engine: Engine) -> Arc<Connection> {
    step("connect", Connection::open(profile(engine), ActivityLog::default())).await.expect("connect")
}

/// Runs a setup or teardown statement, commits it and expects no error.
async fn done(conn: &Connection, sql: &str) {
    let r = apply(conn, sql).await;
    assert!(!matches!(r.outcome, Outcome::Error(_) | Outcome::Unknown(_)), "{sql}: {r:?}");
}

/// The rows of a result as text.
fn text_rows(rs: &ResultSet) -> Vec<Vec<Option<&str>>> {
    (0..rs.row_count()).map(|r| (0..rs.columns.len()).map(|c| rs.cell(r, c)).collect()).collect()
}

/// The summaries of a streamed run.
async fn summaries(conn: &Arc<Connection>, sql: &str, limit: usize) -> Vec<jnana_db::StreamSummary> {
    let (tx, mut rx) = tokio::sync::mpsc::channel(64);
    let runner = conn.clone();
    let sql = sql.to_string();
    let task = jnana_db::spawn(async move { runner.run_streaming(&sql, limit, RunRequest::you(), tx).await });
    let mut out = Vec::new();
    while let Some(event) = step("stream event", rx.recv()).await {
        if let StreamEvent::Done { summary, .. } = event {
            out.push(summary);
        }
    }
    let gated = step("stream end", task).await.expect("the run ran");
    assert!(matches!(gated, Gated::Ran(())), "{gated:?}");
    out
}

#[test]
fn live_oracle_binary_floats() {
    use jnana_db::sql::{RowChange, TableQuery, TableRef, table_query};
    if !enabled() || !oracle_up() {
        return;
    }
    block_on(async {
        let conn = connected(Engine::Oracle).await;
        done(&conn, "DROP TABLE IF EXISTS jnana_bin_floats PURGE").await;
        done(&conn, "CREATE TABLE jnana_bin_floats (id NUMBER PRIMARY KEY, f BINARY_FLOAT, d BINARY_DOUBLE)").await;
        for values in [
            "1, 0.1f, 0.1d",
            "2, 1.5f, -1.5d",
            "3, -BINARY_FLOAT_INFINITY, BINARY_DOUBLE_INFINITY",
            "4, BINARY_FLOAT_NAN, BINARY_DOUBLE_NAN",
            "5, NULL, NULL",
            "6, 1e-45f, 5e-324d",
            "7, -0f, 1e300d",
        ] {
            done(&conn, &format!("INSERT INTO jnana_bin_floats VALUES ({values})")).await;
        }
        let target = TableRef::new("JNANA", "JNANA_BIN_FLOATS");
        let all = TableQuery { sorts: vec![("ID".into(), false)], ..TableQuery::default() };
        let r = one(&conn, &table_query(Engine::Oracle, &target, &all), 100).await;
        let rs = rows(&r);
        let values: Vec<_> = text_rows(rs).into_iter().map(|row| (row[1], row[2])).collect();
        assert_eq!(
            values,
            [
                (Some("0.1"), Some("0.1")),
                (Some("1.5"), Some("-1.5")),
                (Some("-Inf"), Some("Inf")),
                (Some("NaN"), Some("NaN")),
                (None, None),
                (Some("1e-45"), Some("5e-324")),
                // Oracle stores -0 as 0.
                (Some("0"), Some("1e300")),
            ]
        );
        // Many rows, over several fetches.
        let r = one(&conn, "SELECT TO_BINARY_DOUBLE(LEVEL) / 10 FROM dual CONNECT BY LEVEL <= 700", 1000).await;
        let rs = rows(&r);
        assert_eq!(rs.row_count(), 700);
        for i in 0..700 {
            assert_eq!(rs.cell(i, 0).and_then(|v| v.parse().ok()), Some((i + 1) as f64 / 10.0), "row {i}");
        }
        // Bound edits, read back.
        let r = one(&conn, &table_query(Engine::Oracle, &target, &all), 100).await;
        let columns = rows(&r).columns.clone();
        let changes = vec![
            RowChange::Update { key: vec![Some("1".into())], values: vec![(1, Some("-0.3".into())), (2, Some("Inf".into()))] },
            RowChange::Insert { values: vec![(0, Some("8".into())), (1, Some("NaN".into())), (2, Some("-1e-300".into()))] },
        ];
        let applied = step("apply", conn.apply_edits(&target, &columns, &[0], &changes)).await.expect("apply edits");
        assert_eq!(applied.unread, None);
        let saved: Vec<_> = applied
            .saved
            .iter()
            .map(|s| s.cells.as_ref().map(|c| (c[1].as_deref(), c[2].as_deref())).expect("read back"))
            .collect();
        assert_eq!(saved, [(Some("-0.3"), Some("Inf")), (Some("NaN"), Some("-1e-300"))]);
        done(&conn, "DROP TABLE jnana_bin_floats PURGE").await;
        step("close", conn.close()).await;
    });
}

#[test]
fn live_oracle_null_and_empty_values() {
    if !enabled() || !oracle_up() {
        return;
    }
    block_on(async {
        let conn = connected(Engine::Oracle).await;
        done(&conn, "DROP TABLE IF EXISTS jnana_empties PURGE").await;
        done(&conn, "CREATE TABLE jnana_empties (id NUMBER PRIMARY KEY, j JSON, c CLOB, n NCLOB, b BLOB)").await;
        done(&conn, "INSERT INTO jnana_empties VALUES (1, NULL, NULL, NULL, NULL)").await;
        done(&conn, "INSERT INTO jnana_empties VALUES (2, JSON('null'), EMPTY_CLOB(), EMPTY_CLOB(), EMPTY_BLOB())").await;
        done(&conn, "INSERT INTO jnana_empties VALUES (3, NULL, 'x', NULL, NULL)").await;
        let r = one(&conn, "SELECT j, c, n, b FROM jnana_empties ORDER BY id", 100).await;
        // A CLOB comes as text with its row (LONG), where an empty one is
        // sent exactly as NULL; python-oracledb reads None there too. NCLOB
        // and BLOB come as locators, which tell the two apart.
        assert_eq!(
            text_rows(rows(&r)),
            [
                vec![None, None, None, None],
                vec![Some("null"), None, Some(""), Some("")],
                vec![None, Some("x"), None, None],
            ]
        );
        done(&conn, "DROP TABLE jnana_empties PURGE").await;
        step("close", conn.close()).await;
    });
}

/// DBMS_SQL.RETURN_RESULT's sets follow the block's own result.
#[test]
fn live_oracle_implicit_results_arrive() {
    if !enabled() || !oracle_up() {
        return;
    }
    block_on(async {
        let conn = connected(Engine::Oracle).await;
        let block = "DECLARE a SYS_REFCURSOR; b SYS_REFCURSOR; c SYS_REFCURSOR; BEGIN \
             OPEN a FOR SELECT 'x' AS k, LEVEL AS n FROM dual CONNECT BY LEVEL <= 700; DBMS_SQL.RETURN_RESULT(a); \
             OPEN b FOR SELECT 1 AS none FROM dual WHERE 1 = 0; DBMS_SQL.RETURN_RESULT(b); \
             OPEN c FOR SELECT TO_CLOB('x') AS body FROM dual; DBMS_SQL.RETURN_RESULT(c); END;";
        let got = script(&conn, block, 600).await;
        assert_eq!(got.len(), 3, "{got:?}");
        assert!(matches!(got[0].outcome, Outcome::Affected(0)), "{got:?}");
        assert!(got[0].note.as_deref().is_some_and(|n| n.starts_with("1 result set ")), "{:?}", got[0].note);
        let first = rows(&got[1]);
        assert_eq!((first.row_count(), first.truncated), (600, true));
        // A column repeating the row before keeps its value across fetches.
        assert!((0..600).all(|i| first.cell(i, 0) == Some("x") && first.cell(i, 1) == Some((i + 1).to_string().as_str())));
        assert_eq!((rows(&got[2]).columns[0].name.as_str(), rows(&got[2]).row_count()), ("NONE", 0));
        commit_open(&conn).await;
        // None lost, and none marked cut that wasn't, around the fetch sizes.
        for (n, limit) in [(0, 600), (1, 600), (99, 600), (100, 600), (101, 600), (100, 100), (101, 100), (600, 600)] {
            let block = format!(
                "DECLARE a SYS_REFCURSOR; BEGIN OPEN a FOR SELECT 'x' AS k, LEVEL AS n FROM dual \
                 WHERE {n} > 0 CONNECT BY LEVEL <= {n}; DBMS_SQL.RETURN_RESULT(a); END;"
            );
            let got = script(&conn, &block, limit).await;
            let set = rows(&got[1]);
            assert_eq!((set.row_count(), set.truncated), (n.min(limit), n > limit), "{n} rows, limit {limit}");
            assert!(
                (0..set.row_count()).all(|i| set.cell(i, 0) == Some("x") && set.cell(i, 1) == Some((i + 1).to_string().as_str())),
                "{n} rows, limit {limit}"
            );
            commit_open(&conn).await;
        }
        assert_eq!(count(&conn, "SELECT 2 FROM dual").await, "2", "the session is usable");
        step("close", conn.close()).await;
    });
}

#[test]
fn live_oracle_intervals_booleans_rowids_and_national_text() {
    use jnana_db::sql::{RowChange, TableQuery, TableRef, table_query};
    if !enabled() || !oracle_up() {
        return;
    }
    block_on(async {
        let conn = connected(Engine::Oracle).await;
        done(&conn, "DROP TABLE IF EXISTS jnana_spans PURGE").await;
        done(&conn, "DROP TABLE IF EXISTS jnana_iot PURGE").await;
        done(
            &conn,
            "CREATE TABLE jnana_spans (id NUMBER PRIMARY KEY, ym INTERVAL YEAR(4) TO MONTH, \
             ds INTERVAL DAY(3) TO SECOND(6), ok BOOLEAN, nv NVARCHAR2(20))",
        )
        .await;
        done(&conn, "CREATE TABLE jnana_iot (id NUMBER PRIMARY KEY, v NUMBER) ORGANIZATION INDEX").await;
        done(&conn, "INSERT INTO jnana_iot VALUES (1, 1)").await;
        for values in [
            "1, INTERVAL '1-2' YEAR TO MONTH, INTERVAL '1 02:03:04.5' DAY TO SECOND, TRUE, N'héllo 中'",
            "2, INTERVAL '-0-3' YEAR TO MONTH, INTERVAL '-100 00:00:00.000001' DAY(3) TO SECOND, FALSE, NULL",
            "3, NULL, NULL, NULL, NULL",
        ] {
            done(&conn, &format!("INSERT INTO jnana_spans VALUES ({values})")).await;
        }
        let target = TableRef::new("JNANA", "JNANA_SPANS");
        let all = TableQuery { sorts: vec![("ID".into(), false)], ..TableQuery::default() };
        let r = one(&conn, &table_query(Engine::Oracle, &target, &all), 100).await;
        let columns = rows(&r).columns.clone();
        let values: Vec<Vec<Option<&str>>> = text_rows(rows(&r)).into_iter().map(|row| row[1..].to_vec()).collect();
        assert_eq!(
            values,
            [
                vec![Some("+01-02"), Some("+01 02:03:04.500000"), Some("true"), Some("héllo 中")],
                vec![Some("-00-03"), Some("-100 00:00:00.000001"), Some("false"), None],
                vec![None, None, None, None],
            ]
        );
        let changes = vec![RowChange::Update {
            key: vec![Some("3".into())],
            values: vec![(1, Some("-05-11".into())), (2, Some("+12 23:59:59.000001".into())), (3, Some("true".into()))],
        }];
        let applied = step("apply", conn.apply_edits(&target, &columns, &[0], &changes)).await.expect("apply edits");
        let saved = applied.saved[0].cells.as_ref().expect("read back");
        assert_eq!(
            [saved[1].as_deref(), saved[2].as_deref(), saved[3].as_deref()],
            [Some("-05-11"), Some("+12 23:59:59.000001"), Some("true")]
        );
        // ROWIDs as the server writes them, natively and beside a LOB.
        for sql in [
            "SELECT rowid, ROWIDTOCHAR(rowid) FROM jnana_spans",
            "SELECT rowid, ROWIDTOCHAR(rowid), TO_CLOB('x') FROM jnana_spans",
            "SELECT rowid, CAST(rowid AS VARCHAR2(4000)) FROM jnana_iot",
        ] {
            let r = one(&conn, sql, 100).await;
            let rs = rows(&r);
            assert!(rs.row_count() > 0, "{sql}");
            for i in 0..rs.row_count() {
                assert_eq!(rs.cell(i, 0), rs.cell(i, 1), "{sql}");
            }
        }
        // Every new type first, between and last beside a LOB, NULL and not.
        let plain = "SELECT ROWIDTOCHAR(rowid), ym, ds, ok, nv FROM jnana_spans ORDER BY id";
        let plain = one(&conn, plain, 100).await;
        for (sql, rowid, shift) in [
            ("SELECT rowid, ym, ds, ok, nv, TO_CLOB('c') FROM jnana_spans ORDER BY id", 0, 1),
            ("SELECT TO_CLOB('c'), ym, ds, ok, nv, rowid FROM jnana_spans ORDER BY id", 5, 1),
            ("SELECT ym, ds, rowid, TO_CLOB('c'), ok, nv FROM jnana_spans ORDER BY id", 2, 0),
        ] {
            let r = one(&conn, sql, 100).await;
            let (rs, want) = (rows(&r), rows(&plain));
            assert_eq!(rs.row_count(), 3, "{sql}");
            for i in 0..3 {
                assert_eq!(rs.cell(i, rowid), want.cell(i, 0), "{sql}");
                // `ym` and `ds` sit at `shift`, `ok` and `nv` behind them.
                assert_eq!([rs.cell(i, shift), rs.cell(i, shift + 1)], [want.cell(i, 1), want.cell(i, 2)], "{sql}");
                let ok = if shift == 1 { 3 } else { 4 };
                assert_eq!([rs.cell(i, ok), rs.cell(i, ok + 1)], [want.cell(i, 3), want.cell(i, 4)], "{sql}");
            }
        }
        // NCLOB (UTF-16) beside a CLOB, many rows, long and beyond the BMP.
        let r = one(
            &conn,
            "SELECT TO_NCLOB('n' || LEVEL), LEVEL, TO_CLOB('c' || LEVEL), TO_NCLOB(UNISTR('\\D83D\\DE00')), \
             TO_NCLOB(RPAD('é', 4000, 'é')) || TO_NCLOB(RPAD('中', 4000, '中')) FROM dual CONNECT BY LEVEL <= 120",
            200,
        )
        .await;
        let rs = rows(&r);
        assert_eq!(rs.row_count(), 120);
        // RPAD stops at 4000 bytes: at least 1000 of each letter arrive.
        let long = |c: char| std::iter::repeat_n(c, 1000).collect::<String>();
        for i in 0..120 {
            let n = (i + 1).to_string();
            assert_eq!(rs.cell(i, 0), Some(format!("n{n}").as_str()));
            assert_eq!(rs.cell(i, 1), Some(n.as_str()));
            assert_eq!(rs.cell(i, 2), Some(format!("c{n}").as_str()));
            assert_eq!(rs.cell(i, 3), Some("😀"));
            // The byte three-byte letters leave over is padded with a space.
            let text = rs.cell(i, 4).unwrap_or_default().trim_end();
            assert!(text.starts_with(&long('é')) && text.ends_with(&long('中')), "{}", text.chars().count());
        }
        done(&conn, "DROP TABLE jnana_spans PURGE").await;
        done(&conn, "DROP TABLE jnana_iot PURGE").await;
        step("close", conn.close()).await;
    });
}

/// The session's own zone decides what a local timestamp reads as.
#[test]
fn live_oracle_local_timestamps_read_in_the_session_zone() {
    if !enabled() || !oracle_up() {
        return;
    }
    block_on(async {
        let conn = connected(Engine::Oracle).await;
        done(&conn, "DROP TABLE IF EXISTS jnana_ltz PURGE").await;
        done(&conn, "CREATE TABLE jnana_ltz (t TIMESTAMP(6) WITH LOCAL TIME ZONE)").await;
        done(&conn, "ALTER SESSION SET TIME_ZONE = '+05:30'").await;
        done(&conn, "INSERT INTO jnana_ltz VALUES (TIMESTAMP '2026-03-01 10:00:00.000001 +00:00')").await;
        let r = one(&conn, "SELECT t, TO_CHAR(t, 'YYYY-MM-DD HH24:MI:SS.FF6') FROM jnana_ltz", 10).await;
        assert_eq!(rows(&r).cell(0, 0), rows(&r).cell(0, 1), "{r:?}");
        // A named zone, changed in the same session: summer time, and the
        // hour that comes twice when it ends.
        done(&conn, "ALTER SESSION SET TIME_ZONE = 'Europe/London'").await;
        done(&conn, "DELETE FROM jnana_ltz").await;
        for at in ["2026-07-01 12:00:00", "2026-10-25 00:30:00", "2026-10-25 01:30:00"] {
            done(&conn, &format!("INSERT INTO jnana_ltz VALUES (TIMESTAMP '{at} +00:00')")).await;
        }
        let r = one(&conn, "SELECT t FROM jnana_ltz ORDER BY t", 10).await;
        let shown: Vec<String> = (0..3).map(|i| rows(&r).cell(i, 0).unwrap_or_default().to_string()).collect();
        assert_eq!(shown[0], "2026-07-01 13:00:00.000000");
        assert!(shown[1..].iter().all(|s| s.starts_with("2026-10-25 01:30:00.000000")), "{shown:?}");
        assert_ne!(shown[1], shown[2], "the two 01:30s are told apart");
        // Each, written back as shown, is the same moment.
        for text in &shown {
            let sql = format!("SELECT COUNT(*) FROM jnana_ltz WHERE t = TIMESTAMP '{text}'");
            assert_eq!(count(&conn, &sql).await, "1", "{text}");
        }
        done(&conn, "DROP TABLE jnana_ltz PURGE").await;
        step("close", conn.close()).await;
    });
}

/// Objects, nested tables and XMLTYPE are named, never shown as their bytes.
#[test]
fn live_oracle_values_not_decoded_say_so() {
    if !enabled() || !oracle_up() {
        return;
    }
    block_on(async {
        let conn = connected(Engine::Oracle).await;
        done(&conn, "DROP TABLE IF EXISTS jnana_objs PURGE").await;
        done(&conn, "DROP TYPE IF EXISTS jnana_pt FORCE").await;
        done(&conn, "DROP TYPE IF EXISTS jnana_nums FORCE").await;
        done(&conn, "CREATE TYPE jnana_pt AS OBJECT (x NUMBER, y NUMBER);").await;
        done(&conn, "CREATE TYPE jnana_nums AS TABLE OF NUMBER;").await;
        done(
            &conn,
            "CREATE TABLE jnana_objs (id NUMBER PRIMARY KEY, p jnana_pt, n jnana_nums, x XMLTYPE, \
             f BFILE, v VECTOR(3, FLOAT32)) NESTED TABLE n STORE AS jnana_objs_n",
        )
        .await;
        done(
            &conn,
            "INSERT INTO jnana_objs VALUES (1, jnana_pt(1, 2), jnana_nums(1, 2), XMLTYPE('<a/>'), \
             BFILENAME('DATA_PUMP_DIR', 'a.txt'), '[1.5,-2,0]')",
        )
        .await;
        done(&conn, "INSERT INTO jnana_objs (id) VALUES (2)").await;
        let r = one(&conn, "SELECT p, n, x, f, v FROM jnana_objs ORDER BY id", 10).await;
        assert_eq!(
            text_rows(rows(&r)),
            [
                vec![
                    Some(jnana_db::undecodable("JNANA_PT").as_str()),
                    Some(jnana_db::undecodable("JNANA_NUMS").as_str()),
                    Some(jnana_db::undecodable("XMLTYPE").as_str()),
                    Some("BFILENAME('DATA_PUMP_DIR', 'a.txt')"),
                    Some("[1.5,-2,0]"),
                ],
                vec![None, None, None, None, None],
            ]
        );
        assert_eq!(count(&conn, "SELECT 2 FROM dual").await, "2", "the session is usable");
        done(&conn, "DROP TABLE jnana_objs PURGE").await;
        done(&conn, "DROP TYPE jnana_pt FORCE").await;
        done(&conn, "DROP TYPE jnana_nums FORCE").await;
        step("close", conn.close()).await;
    });
}

#[test]
fn live_mysql_bits_bytes_dates_and_times() {
    use jnana_db::sql::{RowChange, TableQuery, TableRef, table_query};
    if !enabled() {
        return;
    }
    block_on(async {
        let conn = connected(Engine::MySql).await;
        done(&conn, "DROP TABLE IF EXISTS jnana_kinds").await;
        done(
            &conn,
            "CREATE TABLE jnana_kinds (id BINARY(2) PRIMARY KEY, one BIT(1), many BIT(8), g GEOMETRY, \
             d DATE, t TIME, y YEAR)",
        )
        .await;
        done(&conn, "SET SESSION sql_mode = ''").await;
        done(
            &conn,
            "INSERT INTO jnana_kinds VALUES (X'0001', b'1', b'01000001', ST_GeomFromText('POINT(0 0)'), \
             '0000-00-00', '-838:59:59', 2026)",
        )
        .await;
        let target = TableRef::new("shop", "jnana_kinds");
        let r = one(&conn, &table_query(Engine::MySql, &target, &TableQuery::default()), 10).await;
        let columns = rows(&r).columns.clone();
        let row = text_rows(rows(&r)).remove(0);
        assert_eq!(row[..3], [Some("0x0001"), Some("1"), Some("65")]);
        // The server's own form: SRID, byte order, type, two zero doubles.
        let point = format!("0x{}{}{}{}", "00000000", "01", "01000000", "0".repeat(32));
        assert_eq!(row[3], Some(point.as_str()));
        assert_eq!(row[4..], [Some("0000-00-00"), Some("-838:59:59"), Some("2026")]);
        // Edited by a key of bytes; a BIT written as its number.
        let changes =
            vec![RowChange::Update { key: vec![Some("0x0001".into())], values: vec![(1, Some("0".into())), (2, Some("170".into()))] }];
        let applied = step("apply", conn.apply_edits(&target, &columns, &[0], &changes)).await.expect("apply edits");
        let saved = applied.saved[0].cells.as_ref().expect("read back");
        assert_eq!([saved[1].as_deref(), saved[2].as_deref()], [Some("0"), Some("170")]);
        if conn.server_info().version.starts_with("MariaDB") {
            let r = one(&conn, "SELECT CAST('::1' AS INET6)", 10).await;
            assert_eq!(rows(&r).cell(0, 0), Some("::1"), "{r:?}");
            commit_open(&conn).await;
        }
        done(&conn, "DROP TABLE jnana_kinds").await;
        step("close", conn.close()).await;
    });
}

#[test]
fn live_postgres_rows_with_no_columns() {
    if !enabled() {
        return;
    }
    block_on(async {
        let conn = connected(Engine::Postgres).await;
        let sql = "select from generate_series(1,3)";
        let r = one(&conn, sql, 100).await;
        let rs = rows(&r);
        assert_eq!((rs.columns.len(), rs.row_count()), (0, 3), "{r:?}");
        let got = summaries(&conn, sql, 100).await;
        assert_eq!(got[0].outcome, StreamOutcome::Rows { count: 3, truncated: false });
        commit_open(&conn).await;
        step("close", conn.close()).await;
    });
}

#[test]
fn live_mysql_a_call_delivers_every_result_set() {
    if !enabled() {
        return;
    }
    block_on(async {
        let conn = connected(Engine::MySql).await;
        done(&conn, "DROP PROCEDURE IF EXISTS jnana_sets").await;
        done(&conn, "DROP TABLE IF EXISTS jnana_sets_log").await;
        done(&conn, "CREATE TABLE jnana_sets_log (id int)").await;
        done(
            &conn,
            "CREATE PROCEDURE jnana_sets() BEGIN \
             SELECT 1 AS a UNION ALL SELECT 2 UNION ALL SELECT 3; \
             INSERT INTO jnana_sets_log VALUES (1); \
             SELECT id, id AS twice FROM jnana_sets_log; \
             SELECT id AS none FROM jnana_sets_log WHERE 1 = 0; \
             SELECT 'last' AS z; \
             END",
        )
        .await;
        // The first set is over the limit: the rest still runs and arrives.
        let got = script(&conn, "CALL jnana_sets()", 2).await;
        commit_open(&conn).await;
        assert_eq!(got.len(), 5, "{got:?}");
        assert_eq!((rows(&got[0]).row_count(), rows(&got[0]).truncated), (2, true));
        assert_eq!(text_rows(rows(&got[1])), [[Some("1"), Some("1")]]);
        assert_eq!((rows(&got[2]).columns[0].name.as_str(), rows(&got[2]).row_count()), ("none", 0));
        assert_eq!(text_rows(rows(&got[3])), [[Some("last")]]);
        // The CALL's closing OK is the server's own count. MariaDB's is the
        // last change made inside (the INSERT), whatever ran after it;
        // MySQL's is the last statement's (a SELECT: none).
        let changed = u64::from(conn.server_info().version.starts_with("MariaDB"));
        assert_eq!(affected(&got[4]), changed);
        assert_eq!(count(&conn, "SELECT count(*) FROM jnana_sets_log").await, "1");

        let streamed = summaries(&conn, "CALL jnana_sets()", 2).await;
        commit_open(&conn).await;
        assert_eq!(streamed[0].outcome, StreamOutcome::Rows { count: 2, truncated: true });
        assert_eq!(streamed[0].more.len(), 4, "{streamed:?}");

        done(&conn, "DROP PROCEDURE jnana_sets").await;
        done(&conn, "DROP TABLE jnana_sets_log").await;
        step("close", conn.close()).await;
    });
}

/// The rows a CALL or a compound statement reads are not rows it changed:
/// one that only reads holds nothing for Commit, one that writes does.
#[test]
fn live_mariadb_a_program_that_only_reads_leaves_nothing_to_commit() {
    if !enabled() {
        return;
    }
    block_on(async {
        let conn = connected(Engine::MySql).await;
        if !conn.server_info().version.starts_with("MariaDB") {
            eprintln!("skipped: MySQL doesn't say what a program wrote");
            return;
        }
        done(&conn, "DROP PROCEDURE IF EXISTS jnana_reads").await;
        done(&conn, "DROP PROCEDURE IF EXISTS jnana_writes").await;
        done(&conn, "DROP PROCEDURE IF EXISTS jnana_writes_and_reads").await;
        done(&conn, "DROP TABLE IF EXISTS jnana_prog").await;
        done(&conn, "CREATE TABLE jnana_prog (id int)").await;
        done(&conn, "INSERT INTO jnana_prog VALUES (1), (2), (3)").await;
        done(&conn, "CREATE PROCEDURE jnana_reads() BEGIN SELECT id FROM jnana_prog; END").await;
        done(&conn, "CREATE PROCEDURE jnana_writes() BEGIN INSERT INTO jnana_prog VALUES (4); END").await;
        done(&conn, "CREATE PROCEDURE jnana_writes_and_reads() BEGIN DELETE FROM jnana_prog WHERE id = 4; SELECT id FROM jnana_prog; END")
            .await;

        for sql in ["CALL jnana_reads()", "BEGIN NOT ATOMIC SELECT id FROM jnana_prog; END"] {
            let got = script(&conn, sql, 100).await;
            assert_eq!(rows(&got[0]).row_count(), 3, "{sql}: {got:?}");
            assert!(got[1..].iter().all(|r| matches!(r.outcome, Outcome::Affected(0))), "{sql}: {got:?}");
            assert!(conn.snapshot().txn.is_none(), "{sql}: nothing to commit");
        }
        // Rows a program puts in a temporary table stay for the next query.
        script(&conn, "BEGIN NOT ATOMIC CREATE TEMPORARY TABLE jnana_kept (id int); INSERT INTO jnana_kept VALUES (7); END", 100).await;
        let kept = script(&conn, "SELECT id FROM jnana_kept", 100).await;
        assert_eq!(rows(&kept[0]).row_count(), 1, "{kept:?}");
        if let Some(t) = conn.snapshot().txn {
            step("roll back", conn.rollback(t.id)).await.expect("rollback");
        }
        for sql in ["CALL jnana_writes()", "BEGIN NOT ATOMIC INSERT INTO jnana_prog VALUES (4); END"] {
            script(&conn, sql, 100).await;
            let t = conn.snapshot().txn.expect("the write waits for Commit");
            assert_eq!((t.writes.len(), t.rows_changed, t.uncounted()), (1, 1, false), "{sql}");
            step("roll back", conn.rollback(t.id)).await.expect("rollback");
        }
        done(&conn, "INSERT INTO jnana_prog VALUES (4)").await;
        for sql in ["CALL jnana_writes_and_reads()", "BEGIN NOT ATOMIC DELETE FROM jnana_prog WHERE id = 4; SELECT id FROM jnana_prog; END"] {
            let got = script(&conn, sql, 100).await;
            assert_eq!(rows(&got[0]).row_count(), 3, "{sql}: {got:?}");
            let t = conn.snapshot().txn.expect("the write waits for Commit");
            assert_eq!((t.rows_changed, t.uncounted()), (0, true), "{sql}: no number that isn't one");
            step("roll back", conn.rollback(t.id)).await.expect("rollback");
        }
        // One that ends the open transaction itself says so.
        script(&conn, "UPDATE jnana_prog SET id = 40 WHERE id = 4", 100).await;
        assert!(conn.snapshot().txn.is_some(), "the write waits for Commit");
        let got = script(&conn, "BEGIN NOT ATOMIC COMMIT; END", 100).await;
        assert!(conn.snapshot().txn.is_none(), "{got:?}");
        assert!(got.iter().any(|r| r.note.as_deref().is_some_and(|n| n.contains("ended the open transaction (1 write)"))), "{got:?}");
        done(&conn, "DROP PROCEDURE jnana_reads").await;
        done(&conn, "DROP PROCEDURE jnana_writes").await;
        done(&conn, "DROP PROCEDURE jnana_writes_and_reads").await;
        done(&conn, "DROP TABLE jnana_prog").await;
        step("close", conn.close()).await;
    });
}

/// What a function or procedure puts in a temporary table is still there for
/// the next statement: Jnana's own transaction around the run takes nothing
/// of it back, and neither run says it did.
#[test]
fn live_mysql_rows_put_in_a_temporary_table_stay() {
    if !enabled() {
        return;
    }
    block_on(async {
        let conn = connected(Engine::MySql).await;
        done(&conn, "DROP FUNCTION IF EXISTS jnana_fill_f").await;
        done(&conn, "DROP PROCEDURE IF EXISTS jnana_fill_p").await;
        done(&conn, "CREATE TEMPORARY TABLE jnana_filled (id int) ENGINE=InnoDB").await;
        done(&conn, "CREATE FUNCTION jnana_fill_f() RETURNS int MODIFIES SQL DATA BEGIN INSERT INTO jnana_filled VALUES (1); RETURN 1; END").await;
        done(&conn, "CREATE PROCEDURE jnana_fill_p() BEGIN INSERT INTO jnana_filled VALUES (2); END").await;

        // A SELECT, in Jnana's read-only transaction.
        let got = script(&conn, "SELECT jnana_fill_f()", 10).await;
        assert_eq!(rows(&got[0]).row_count(), 1, "{got:?}");
        assert!(conn.snapshot().txn.is_none());
        let kept = script(&conn, "SELECT id FROM jnana_filled", 10).await;
        assert_eq!(rows(&kept[0]).row_count(), 1, "the function's row: {kept:?}");

        // A CALL, which may wait for Commit: either way its row is there.
        script(&conn, "CALL jnana_fill_p()", 10).await;
        let kept = script(&conn, "SELECT id FROM jnana_filled ORDER BY id", 10).await;
        assert_eq!(rows(&kept[0]).row_count(), 2, "the procedure's row: {kept:?}");
        if let Some(t) = conn.snapshot().txn {
            step("commit", conn.commit(t.id)).await.expect("commit");
        }
        done(&conn, "DROP FUNCTION jnana_fill_f").await;
        done(&conn, "DROP PROCEDURE jnana_fill_p").await;
        step("close", conn.close()).await;
    });
}

/// `SET @x = f()` where `f` writes opens a transaction on the server that the
/// statement's words don't show (autocommit is off): it is tracked from the
/// server's flag, so what Jnana sends next neither commits nor undoes it, and
/// whatever would end it asks.
#[test]
fn live_mysql_a_transaction_a_set_opens_is_seen_and_left_alone() {
    if !enabled() {
        return;
    }
    block_on(async {
        let conn = connected(Engine::MySql).await;
        let other = connected(Engine::MySql).await;
        done(&conn, "DROP FUNCTION IF EXISTS jnana_unseen_f").await;
        done(&conn, "DROP TABLE IF EXISTS jnana_unseen").await;
        done(&conn, "CREATE TABLE jnana_unseen (id int) ENGINE=InnoDB").await;
        done(&conn, "CREATE FUNCTION jnana_unseen_f() RETURNS int MODIFIES SQL DATA BEGIN INSERT INTO jnana_unseen VALUES (1); RETURN 1; END").await;
        let count = async |conn: &Connection| {
            let got = script(conn, "SELECT count(*) FROM jnana_unseen", 10).await;
            rows(&got[0]).cell(0, 0).map(str::to_string)
        };

        // What follows it: a plain read, a read that calls a function, a
        // write. None commits the function's row or undoes it.
        for next in ["SELECT 1", "SELECT jnana_unseen_f()", "INSERT INTO jnana_unseen VALUES (2)"] {
            script(&conn, "SET @x = jnana_unseen_f()", 10).await;
            let t = conn.snapshot().txn.expect("the server's flag: one is open");
            assert!(t.writes.is_empty() && !t.uncounted(), "nothing counted in it");
            script(&conn, next, 10).await;
            assert_eq!(conn.snapshot().txn.map(|now| now.id), Some(t.id), "{next}: the same one");
            assert_ne!(count(&conn).await.as_deref(), Some("0"), "{next}: the row is still there");
            assert_eq!(count(&other).await.as_deref(), Some("0"), "{next}: nobody committed it");
            step("roll back", conn.rollback(t.id)).await.expect("rollback");
            assert_eq!(count(&conn).await.as_deref(), Some("0"), "{next}");
        }

        done(&conn, "DROP FUNCTION jnana_unseen_f").await;
        done(&conn, "DROP TABLE jnana_unseen").await;
        step("close", conn.close()).await;
        step("close", other.close()).await;
    });
}

/// On a read-only MySQL connection a read leaves no transaction behind, so
/// nothing after it is said to have one open, for the user or an agent, and a
/// later read sees what has been committed since.
#[test]
fn live_mysql_a_read_only_connection_holds_no_transaction_after_a_read() {
    use jnana_db::Runner::{Agent, User};
    if !enabled() {
        return;
    }
    block_on(async {
        let writer = connected(Engine::MySql).await;
        done(&writer, "DROP TABLE IF EXISTS jnana_ro").await;
        done(&writer, "CREATE TABLE jnana_ro (id int) ENGINE=InnoDB").await;
        let mut p = profile(Engine::MySql);
        p.read_only = true;
        let reader = step("connect", Connection::open(p, ActivityLog::default())).await.expect("connect");
        for sql in ["SELECT id FROM jnana_ro", "USE shop", "SET @x = 1"] {
            script(&reader, sql, 10).await;
            assert!(reader.snapshot().txn.is_none(), "{sql}");
        }
        done(&writer, "INSERT INTO jnana_ro VALUES (1)").await;
        let got = script(&reader, "SELECT id FROM jnana_ro", 10).await;
        assert_eq!(rows(&got[0]).row_count(), 1, "not the first read's snapshot: {got:?}");

        let agent = jnana_db::AgentSession { name: "jnana live test".into(), read_only: true, ask_writes: false };
        let defaults = jnana_db::console::ConsoleDefaults::native(Engine::MySql);
        let t = step("open", writer.open_terminal_for(Borrower(9402), &defaults, Some(agent), Some("Qa31Bot"))).await.expect("open");
        for who in [Agent, User] {
            for sql in ["SELECT id FROM jnana_ro", "USE shop", "SET @x = 1"] {
                ok_by(&t, who, sql).await;
                // The user's own run is read-write, where SET opens nothing either.
                assert!(t.snapshot().txn.is_none(), "{who:?}: {sql}");
            }
        }
        done(&writer, "DROP TABLE jnana_ro").await;
        step("close", reader.close()).await;
        step("close", writer.close()).await;
    });
}

/// The session says whether an agent's statement opened the open transaction,
/// which is what a terminal goes by: never the person's, however it opened.
#[test]
fn live_the_session_says_whose_statement_opened_the_transaction() {
    use jnana_db::Runner::{Agent, User};
    if !enabled() {
        return;
    }
    block_on(async {
        for engine in [Engine::Postgres, Engine::MySql] {
            let conn = connected(engine).await;
            let agent = jnana_db::AgentSession { name: "jnana live test".into(), read_only: false, ask_writes: false };
            let defaults = jnana_db::console::ConsoleDefaults::native(engine);
            let t = step("open", conn.open_terminal_for(Borrower(9403), &defaults, Some(agent), Some("Qa31Bot"))).await.expect("open");
            for (who, theirs) in [(User, false), (Agent, true)] {
                ok_by(&t, who, "BEGIN").await;
                let id = t.snapshot().txn.expect("open").id;
                assert_eq!(t.agent_opened_txn(), theirs, "{engine:?} {who:?}");
                step("roll back", t.rollback(id)).await.expect("rollback");
            }
            step("close", conn.close()).await;
        }
    });
}

/// An agent's terminal on `engine` with an empty `jnana_held`: what the rows
/// of docs/CASES.md table A about the open transaction's contents run on.
async fn held_terminal(engine: Engine) -> (Arc<Connection>, jnana_db::console::TerminalSession) {
    let conn = connected(engine).await;
    apply(&conn, "DROP TABLE jnana_held").await;
    done(&conn, if engine == Engine::Oracle { "CREATE TABLE jnana_held (id NUMBER)" } else { "CREATE TABLE jnana_held (id int)" }).await;
    let agent = jnana_db::AgentSession { name: "jnana live test".into(), read_only: false, ask_writes: false };
    let defaults = jnana_db::console::ConsoleDefaults::native(engine);
    let t = step("open", conn.open_terminal_for(Borrower(9404), &defaults, Some(agent), Some("Qa31Bot"))).await.expect("open");
    (conn, t)
}

/// The BEGIN of `engine` (Oracle has none: its first write opens).
fn begins(engine: Engine) -> Option<&'static str> {
    match engine {
        Engine::Postgres => Some("BEGIN"),
        Engine::MySql => Some("START TRANSACTION"),
        Engine::Oracle => None,
    }
}

/// Who opened `t`'s open transaction, the person's share of it, and the
/// writes counted of the person and of the agent.
fn held_by(t: &jnana_db::console::TerminalSession) -> (Option<Party>, Option<Share>, usize, usize) {
    let txn = t.snapshot().txn.expect("open");
    let held = txn.held();
    let agent = held.shares.iter().find(|s| s.by != Party::You).map(|s| s.by.clone());
    let agents = agent.map_or(0, |by| txn.writes.counted_by(&by));
    (held.opened_by.clone(), held.yours().cloned(), txn.writes.counted_by(&Party::You), agents)
}

async fn roll_back_held(t: &jnana_db::console::TerminalSession) {
    if let Some(open) = t.snapshot().txn {
        step("roll back", t.rollback(open.id)).await.expect("rollback");
    }
}

/// T01, T02, T11: the transaction is of whoever's statement opened it.
#[test]
fn live_t01_t02_t11_who_opened_it() {
    use jnana_db::Runner::{Agent, User};
    if !enabled() {
        return;
    }
    block_on(async {
        for engine in Engine::ALL {
            let (conn, t) = held_terminal(engine).await;
            let insert = "INSERT INTO jnana_held VALUES (1)";
            for who in [User, Agent] {
                for opens in begins(engine).into_iter().chain([insert]) {
                    ok_by(&t, who, opens).await;
                    let (opened_by, yours, mine, agents) = held_by(&t);
                    let wrote = usize::from(opens == insert);
                    match who {
                        User => {
                            assert_eq!(opened_by, Some(Party::You), "{engine:?} {opens}");
                            assert!(yours.is_some_and(|s| s.ran && s.wrote == (wrote == 1)), "{engine:?} {opens}");
                            assert_eq!((mine, agents), (wrote, 0), "{engine:?} {opens}");
                            assert!(!t.agent_opened_txn(), "{engine:?} {opens}");
                        }
                        Agent => {
                            assert!(matches!(opened_by, Some(Party::Agent(_))), "{engine:?} {opens}: {opened_by:?}");
                            assert_eq!(yours, None, "{engine:?} {opens}");
                            assert_eq!((mine, agents), (0, wrote), "{engine:?} {opens}");
                            assert!(t.agent_opened_txn() && !t.persons_change_open(), "{engine:?} {opens}");
                        }
                    }
                    roll_back_held(&t).await;
                }
            }
            apply(&conn, "DROP TABLE jnana_held").await;
            step("close", conn.close()).await;
        }
    });
}

/// T19, T20, T23: what you run in the agent's is known, a read and a failed
/// statement included, and only a write counts as your change.
#[test]
fn live_t19_t20_t23_what_you_ran_in_the_agents() {
    use jnana_db::Runner::{Agent, User};
    if !enabled() {
        return;
    }
    block_on(async {
        for engine in Engine::ALL {
            let (conn, t) = held_terminal(engine).await;
            for sql in begins(engine).into_iter().chain(["INSERT INTO jnana_held VALUES (1)"]) {
                ok_by(&t, Agent, sql).await;
            }
            ok_by(&t, User, "SELECT id FROM jnana_held").await;
            let (opened_by, yours, mine, agents) = held_by(&t);
            assert!(matches!(opened_by, Some(Party::Agent(_))), "{engine:?}");
            assert!(yours.is_some_and(|s| s.ran && !s.wrote), "{engine:?}: only a read");
            assert_eq!((mine, agents), (0, 1), "{engine:?}");
            assert!(!t.persons_change_open(), "{engine:?}");
            ok_by(&t, User, "INSERT INTO jnana_held VALUES (2)").await;
            assert!(t.persons_change_open(), "{engine:?}");
            roll_back_held(&t).await;
            for sql in begins(engine).into_iter().chain(["INSERT INTO jnana_held VALUES (1)"]) {
                ok_by(&t, Agent, sql).await;
            }
            let failed = typed_by(&t, User, "SELECT nope FROM jnana_held").await;
            assert!(matches!(failed, Outcome::Error(_)), "{engine:?}: {failed:?}");
            let (_, yours, mine, _) = held_by(&t);
            assert!(yours.is_some_and(|s| s.ran && !s.wrote), "{engine:?}: a failed statement ran all the same");
            assert_eq!(mine, 0, "{engine:?}");
            roll_back_held(&t).await;
            apply(&conn, "DROP TABLE jnana_held").await;
            step("close", conn.close()).await;
        }
    });
}

/// T24, T25: what a ROLLBACK TO takes back leaves the count, whoever's it
/// was.
#[test]
fn live_t24_t25_what_a_savepoint_takes_back_leaves_the_count() {
    use jnana_db::Runner::{Agent, User};
    if !enabled() {
        return;
    }
    block_on(async {
        for engine in Engine::ALL {
            let (conn, t) = held_terminal(engine).await;
            for sql in begins(engine).into_iter().chain(["INSERT INTO jnana_held VALUES (1)"]) {
                ok_by(&t, Agent, sql).await;
            }
            ok_by(&t, User, "SAVEPOINT a").await;
            ok_by(&t, User, "INSERT INTO jnana_held VALUES (2)").await;
            ok_by(&t, Agent, "INSERT INTO jnana_held VALUES (3)").await;
            let (_, _, mine, agents) = held_by(&t);
            assert_eq!((mine, agents), (1, 2), "{engine:?}");
            ok_by(&t, User, "ROLLBACK TO SAVEPOINT a").await;
            let (_, _, mine, agents) = held_by(&t);
            assert_eq!((mine, agents), (0, 1), "{engine:?}");
            roll_back_held(&t).await;
            apply(&conn, "DROP TABLE jnana_held").await;
            step("close", conn.close()).await;
        }
    });
}

/// Release: the agent lets go of what it had in it, which is yours to end.
#[test]
fn live_release_leaves_the_authors_and_marks_the_agents_let_go() {
    use jnana_db::Runner::Agent;
    if !enabled() {
        return;
    }
    block_on(async {
        for engine in Engine::ALL {
            let (conn, t) = held_terminal(engine).await;
            for sql in begins(engine).into_iter().chain(["INSERT INTO jnana_held VALUES (1)"]) {
                ok_by(&t, Agent, sql).await;
            }
            t.release_to_user();
            let (opened_by, yours, mine, agents) = held_by(&t);
            // Who wrote it stays said; that it was let go of is its own mark.
            assert!(matches!(opened_by, Some(Party::Agent(_))), "{engine:?}");
            assert_eq!((yours, mine, agents), (None, 0, 1), "{engine:?}");
            let txn = t.snapshot().txn.expect("open");
            assert!(txn.held().shares.iter().all(|s| s.released), "{engine:?}");
            assert_eq!(txn.writes.counted_for_you().len(), 1, "{engine:?}");
            assert!(!t.agent_opened_txn() && t.persons_change_open(), "{engine:?}");
            roll_back_held(&t).await;
            apply(&conn, "DROP TABLE jnana_held").await;
            step("close", conn.close()).await;
        }
    });
}

/// T06: rows you load with `\copy` are a change of yours.
#[test]
fn live_t06_rows_you_copy_in_are_yours() {
    if !enabled() {
        return;
    }
    block_on(async {
        for engine in [Engine::Postgres, Engine::MySql] {
            let (conn, t) = held_terminal(engine).await;
            t.set_runner(jnana_db::Runner::User);
            let columns = vec!["id".to_string()];
            let format = jnana_db::console::DataFormat::csv();
            let loaded = step("copy in", jnana_db::console::copy_in(&t, "jnana_held", &columns, &format, "7\n", RunRequest::you())).await.expect("copy");
            assert!(matches!(loaded, Gated::Ran(1)), "{engine:?}: {loaded:?}");
            let (opened_by, yours, mine, _) = held_by(&t);
            assert_eq!(opened_by, Some(Party::You), "{engine:?}");
            assert!(yours.is_some_and(|s| s.wrote), "{engine:?}");
            assert_eq!(mine, 1, "{engine:?}");
            roll_back_held(&t).await;
            apply(&conn, "DROP TABLE jnana_held").await;
            step("close", conn.close()).await;
        }
    });
}

/// The error `out` was, or a panic.
fn failed(out: Outcome) -> String {
    match out {
        Outcome::Error(e) => e,
        other => panic!("expected an error, got {other:?}"),
    }
}

/// T63, T64, T65: on PostgreSQL an agent's failed statement in a shared
/// transaction costs nothing else, also where you only began or only read,
/// and its own savepoints work as typed.
#[test]
fn live_t63_t64_t65_postgres_an_agents_failure_costs_only_itself() {
    use jnana_db::Runner::{Agent, User};
    if !enabled() {
        return;
    }
    block_on(async {
        let (conn, t) = held_terminal(Engine::Postgres).await;
        // T64: only a BEGIN of yours, then only a read.
        for yours in [&["BEGIN"][..], &["BEGIN", "SELECT 1"][..]] {
            for sql in yours {
                ok_by(&t, User, sql).await;
            }
            let said = failed(typed_by(&t, Agent, "SELECT nope").await);
            assert!(said.contains("Only this statement was undone"), "{said}");
            ok_by(&t, User, "INSERT INTO jnana_held VALUES (1)").await;
            roll_back_held(&t).await;
        }
        // T63: your change stays, and the next write works.
        for sql in ["BEGIN", "INSERT INTO jnana_held VALUES (1)"] {
            ok_by(&t, User, sql).await;
        }
        failed(typed_by(&t, Agent, "INSERT INTO jnana_held VALUES ('x')").await);
        assert!(!t.snapshot().txn.expect("open").aborted());
        ok_by(&t, User, "INSERT INTO jnana_held VALUES (2)").await;
        let (_, _, mine, agents) = held_by(&t);
        assert_eq!((mine, agents), (2, 0));
        // T65: the agent's own SAVEPOINT, ROLLBACK TO and RELEASE.
        for sql in ["SAVEPOINT theirs", "INSERT INTO jnana_held VALUES (3)", "ROLLBACK TO SAVEPOINT theirs", "RELEASE SAVEPOINT theirs"] {
            ok_by(&t, Agent, sql).await;
        }
        let (_, _, mine, agents) = held_by(&t);
        assert_eq!((mine, agents), (2, 0));
        roll_back_held(&t).await;
        apply(&conn, "DROP TABLE jnana_held").await;
        step("close", conn.close()).await;
    });
}

/// T66: an agent never takes a savepoint name of yours, nor releases yours.
#[test]
fn live_t66_an_agent_cannot_move_or_release_your_savepoint() {
    use jnana_db::Runner::{Agent, User};
    if !enabled() {
        return;
    }
    block_on(async {
        for engine in Engine::ALL {
            let (conn, t) = held_terminal(engine).await;
            for sql in begins(engine).into_iter().chain(["INSERT INTO jnana_held VALUES (1)", "SAVEPOINT mine"]) {
                ok_by(&t, User, sql).await;
            }
            for sql in ["SAVEPOINT mine", "RELEASE SAVEPOINT mine"] {
                // Oracle has no RELEASE.
                if engine == Engine::Oracle && sql.starts_with("RELEASE") {
                    continue;
                }
                let said = failed(typed_by(&t, Agent, sql).await);
                assert!(said.starts_with("Not run"), "{engine:?} {sql}: {said}");
            }
            // In other letters, and quoted.
            let quoted = if engine == Engine::MySql { "SAVEPOINT `Mine`" } else { "SAVEPOINT \"MINE\"" };
            for sql in ["SAVEPOINT MINE", quoted] {
                let said = failed(typed_by(&t, Agent, sql).await);
                assert!(said.starts_with("Not run"), "{engine:?} {sql}: {said}");
            }
            ok_by(&t, User, "ROLLBACK TO SAVEPOINT mine").await;
            roll_back_held(&t).await;
            apply(&conn, "DROP TABLE jnana_held").await;
            step("close", conn.close()).await;
        }
    });
}

/// T70: MySQL and MariaDB roll everything back where an agent's write is the
/// victim of a deadlock: said at once, with your statements to run again.
#[test]
fn live_t70_a_deadlock_of_an_agents_write_says_what_you_lost() {
    use jnana_db::Runner::{Agent, User};
    if !enabled() {
        return;
    }
    block_on(async {
        let (conn, t) = held_terminal(Engine::MySql).await;
        done(&conn, "INSERT INTO jnana_held VALUES (1), (2), (3), (4), (5)").await;
        done(&conn, "ALTER TABLE jnana_held ADD PRIMARY KEY (id)").await;
        let other = connected(Engine::MySql).await;
        for sql in ["BEGIN", "UPDATE jnana_held SET id = id WHERE id = 1"] {
            ok_by(&t, User, sql).await;
        }
        // The heavier one, so that the server picks the agent's.
        script(&other, "START TRANSACTION", 10).await;
        script(&other, "UPDATE jnana_held SET id = id + 100 WHERE id IN (2, 3, 4, 5)", 10).await;
        let theirs = script(&other, "UPDATE jnana_held SET id = id WHERE id = 1", 10);
        let agents = async {
            tokio::time::sleep(Duration::from_millis(500)).await;
            typed_by(&t, Agent, "UPDATE jnana_held SET id = id WHERE id = 102").await
        };
        let (_, out) = tokio::join!(theirs, agents);
        let said = failed(out);
        assert!(said.contains("rolled back the whole transaction") && said.contains("1 change is lost") && said.contains("WHERE id = 1"), "{said}");
        assert!(t.snapshot().txn.is_none());
        // Kept for the line in front, once.
        let ended = t.take_agent_ended().expect("kept");
        assert_eq!((ended.how, ended.yours.len()), (jnana_db::EndedHow::RolledBack, 1));
        assert_eq!(t.take_agent_ended(), None);
        commit_open(&other).await;
        step("close", other.close()).await;
        apply(&conn, "DROP TABLE jnana_held").await;
        step("close", conn.close()).await;
    });
}

/// The agent of the door tests, with the person's word for what it runs.
fn agent_with(word: Option<jnana_db::Word>) -> jnana_db::Who {
    jnana_db::Who::Agent(Some(jnana_db::AgentNote { name: "jnana live test".into(), session: Some("live".into()), word, ..Default::default() }))
}

/// Whether the agent's statement waits for the person's word.
fn needs_word(out: &Outcome) -> bool {
    matches!(out, Outcome::Error(e) if e == jnana_db::NEEDS_WORD)
}

/// T29, T31, T33, T77: over something of yours a COMMIT or a ROLLBACK needs
/// your word and a BEGIN isn't sent; "Always allow" covers what saves, never
/// what loses.
#[test]
fn live_t29_t31_t33_t77_the_doors() {
    use jnana_db::Runner::{Agent, User};
    use jnana_db::Word::Always;
    if !enabled() {
        return;
    }
    block_on(async {
        for engine in Engine::ALL {
            let (conn, t) = held_terminal(engine).await;
            for sql in begins(engine).into_iter().chain(["INSERT INTO jnana_held VALUES (1)"]) {
                ok_by(&t, User, sql).await;
            }
            for sql in ["COMMIT", "ROLLBACK"] {
                let out = typed_as(&t, Agent, agent_with(None), sql).await;
                assert!(needs_word(&out), "{engine:?} {sql}: {out:?}");
            }
            if let Some(begin) = begins(engine) {
                let said = failed(typed_as(&t, Agent, agent_with(Some(Always)), begin).await);
                assert!(said.contains("already open"), "{engine:?}: {said}");
            }
            // It writes in yours as ever, and rolls back nothing of it.
            let out = typed_as(&t, Agent, agent_with(None), "INSERT INTO jnana_held VALUES (2)").await;
            assert!(!matches!(out, Outcome::Error(_)), "{engine:?}: {out:?}");
            let out = typed_as(&t, Agent, agent_with(Some(Always)), "ROLLBACK").await;
            assert!(needs_word(&out), "{engine:?}: {out:?}");
            assert!(t.persons_change_open(), "{engine:?}");
            let out = typed_as(&t, Agent, agent_with(Some(Always)), "COMMIT").await;
            assert!(!matches!(out, Outcome::Error(_) | Outcome::Unknown(_)), "{engine:?}: {out:?}");
            assert!(t.snapshot().txn.is_none(), "{engine:?}");
            apply(&conn, "DROP TABLE jnana_held").await;
            step("close", conn.close()).await;
        }
    });
}

/// T84, T88: Allow is good for exactly what was seen.
#[test]
fn live_t84_t88_a_permission_is_good_for_what_was_seen() {
    use jnana_db::Runner::{Agent, User};
    use jnana_db::{Verdict, Word::Once};
    if !enabled() {
        return;
    }
    block_on(async {
        for engine in Engine::ALL {
            let (conn, t) = held_terminal(engine).await;
            for sql in begins(engine).into_iter().chain(["INSERT INTO jnana_held VALUES (1)"]) {
                ok_by(&t, User, sql).await;
            }
            let seen = || match t.judge("COMMIT", &agent_with(None)) {
                Verdict::NeedsWord(asked) => asked.seen,
                other => panic!("{engine:?}: {other:?}"),
            };
            let old = seen();
            ok_by(&t, User, "INSERT INTO jnana_held VALUES (2)").await;
            let out = typed_as(&t, Agent, agent_with(Some(Once(old.clone()))), "COMMIT").await;
            assert!(needs_word(&out), "{engine:?}: changed since: {out:?}");
            let new = seen();
            // Reading changes nothing of what was seen.
            ok_by(&t, User, "SELECT count(*) FROM jnana_held").await;
            let out = typed_as(&t, Agent, agent_with(Some(Once(new))), "COMMIT").await;
            assert!(!matches!(out, Outcome::Error(_) | Outcome::Unknown(_)), "{engine:?}: {out:?}");
            apply(&conn, "DROP TABLE jnana_held").await;
            step("close", conn.close()).await;
        }
    });
}

/// T32: the card of an input that writes and commits: the agent's own writes
/// of that input don't spend the Allow.
#[test]
fn live_t32_a_permission_outlives_the_agents_own_writes() {
    use jnana_db::Runner::{Agent, User};
    use jnana_db::{Verdict, Word::Once};
    if !enabled() {
        return;
    }
    block_on(async {
        for engine in Engine::ALL {
            let (conn, t) = held_terminal(engine).await;
            for sql in begins(engine).into_iter().chain(["INSERT INTO jnana_held VALUES (1)"]) {
                ok_by(&t, User, sql).await;
            }
            let Verdict::NeedsWord(asked) = t.judge("COMMIT", &agent_with(None)) else { panic!("{engine:?}") };
            let seen = asked.seen.for_input(&["INSERT INTO jnana_held VALUES (2)".to_string()]);
            for sql in ["INSERT INTO jnana_held VALUES (2)", "COMMIT"] {
                let out = typed_as(&t, Agent, agent_with(Some(Once(seen.clone()))), sql).await;
                assert!(!matches!(out, Outcome::Error(_) | Outcome::Unknown(_)), "{engine:?} {sql}: {out:?}");
            }
            assert!(t.snapshot().txn.is_none(), "{engine:?}");
            apply(&conn, "DROP TABLE jnana_held").await;
            step("close", conn.close()).await;
        }
    });
}

/// T77: an agent sets nothing of how your transaction, or your next ones,
/// run, also where nothing of yours is in it yet.
#[test]
fn live_t77_an_agent_doesnt_set_how_your_transaction_runs() {
    use jnana_db::Runner::{Agent, User};
    if !enabled() {
        return;
    }
    block_on(async {
        for engine in [Engine::Postgres, Engine::MySql] {
            let (conn, t) = held_terminal(engine).await;
            for sql in begins(engine).into_iter().chain(["SELECT 1"]) {
                ok_by(&t, User, sql).await;
            }
            let sqls: &[&str] = if engine == Engine::Postgres {
                &["BEGIN READ ONLY", "SET TRANSACTION READ ONLY", "SET SESSION CHARACTERISTICS AS TRANSACTION READ ONLY", "SET transaction_read_only = on"]
            } else {
                &["START TRANSACTION READ ONLY", "SET SESSION TRANSACTION READ ONLY", "SET TRANSACTION ISOLATION LEVEL SERIALIZABLE"]
            };
            for sql in sqls {
                let said = failed(typed_as(&t, Agent, agent_with(None), sql).await);
                assert!(said.contains("already open"), "{engine:?} {sql}: {said}");
            }
            ok_by(&t, User, "INSERT INTO jnana_held VALUES (1)").await;
            roll_back_held(&t).await;
            apply(&conn, "DROP TABLE jnana_held").await;
            step("close", conn.close()).await;
        }
    });
}

/// T63: after a conflict at SERIALIZABLE only the statement is undone, and
/// nothing says that the transaction goes on: its COMMIT may lose it all.
#[test]
fn live_t63_a_conflict_is_not_told_as_going_on() {
    use jnana_db::Runner::{Agent, User};
    if !enabled() {
        return;
    }
    block_on(async {
        let (conn, t) = held_terminal(Engine::Postgres).await;
        done(&conn, "INSERT INTO jnana_held VALUES (1)").await;
        commit_open(&conn).await;
        let other = connected(Engine::Postgres).await;
        for sql in ["BEGIN ISOLATION LEVEL SERIALIZABLE", "SELECT id FROM jnana_held"] {
            ok_by(&t, User, sql).await;
        }
        done(&other, "UPDATE jnana_held SET id = 2").await;
        commit_open(&other).await;
        let said = failed(typed_as(&t, Agent, agent_with(None), "UPDATE jnana_held SET id = 3").await);
        assert!(said.contains("COMMIT may still fail") && !said.contains("goes on"), "{said}");
        roll_back_held(&t).await;
        step("close", other.close()).await;
        apply(&conn, "DROP TABLE jnana_held").await;
        step("close", conn.close()).await;
    });
}

/// T75: what commits by itself has saved your rows also when it fails.
#[test]
fn live_t75_a_failed_statement_that_commits_has_saved_your_rows() {
    use jnana_db::Runner::User;
    if !enabled() {
        return;
    }
    block_on(async {
        let (conn, t) = held_terminal(Engine::MySql).await;
        let other = connected(Engine::MySql).await;
        ok_by(&t, User, "SET SESSION lock_wait_timeout = 1").await;
        // One that fails at once, and one that waits for the table in vain.
        for sql in ["CREATE TABLE jnana_held (id int)", "ALTER TABLE jnana_held ADD COLUMN c int"] {
            if sql.starts_with("ALTER") {
                // Holds the table's metadata until its transaction ends.
                script(&other, "START TRANSACTION", 10).await;
                script(&other, "SELECT id FROM jnana_held", 10).await;
            }
            for sql in ["START TRANSACTION", "CREATE TEMPORARY TABLE IF NOT EXISTS jnana_note (id int)", "INSERT INTO jnana_note VALUES (1)"] {
                ok_by(&t, User, sql).await;
            }
            let said = failed(typed_by(&t, User, sql).await);
            assert!(said.contains("committed") && !said.contains("unknown"), "{sql}: {said}");
            assert!(t.snapshot().txn.is_none(), "{sql}");
        }
        commit_open(&other).await;
        step("close", other.close()).await;
        apply(&conn, "DROP TABLE jnana_held").await;
        step("close", conn.close()).await;
    });
}

/// T81: any KILL of an agent's over something of yours loses, as the
/// connection an expression names may be this one.
#[test]
fn live_t81_an_agents_kill_is_the_loses_door() {
    use jnana_db::Runner::{Agent, User};
    if !enabled() {
        return;
    }
    block_on(async {
        let (conn, t) = held_terminal(Engine::MySql).await;
        for sql in ["START TRANSACTION", "INSERT INTO jnana_held VALUES (1)"] {
            ok_by(&t, User, sql).await;
        }
        for sql in ["KILL CONNECTION_ID()", "KILL 1 + 0", "/*! KILL */ CONNECTION_ID()"] {
            let out = typed_as(&t, Agent, agent_with(Some(jnana_db::Word::Always)), sql).await;
            assert!(needs_word(&out), "{sql}: {out:?}");
        }
        assert!(t.persons_change_open());
        roll_back_held(&t).await;
        apply(&conn, "DROP TABLE jnana_held").await;
        step("close", conn.close()).await;
    });
}

/// An error past the row limit is the statement's failure: an agent's costs
/// only itself, and your own says that the transaction has failed.
#[test]
fn live_t63_an_error_past_the_row_limit_is_a_failure() {
    use jnana_db::Runner::{Agent, User};
    if !enabled() {
        return;
    }
    block_on(async {
        let (conn, t) = held_terminal(Engine::Postgres).await;
        // A bad value in the 300th row; `typed_by` keeps 100.
        let read = "SELECT CASE WHEN n = 300 THEN 'x' ELSE n::text END::int FROM generate_series(1, 400) n";
        for sql in ["BEGIN", "INSERT INTO jnana_held VALUES (1)"] {
            ok_by(&t, User, sql).await;
        }
        typed_as(&t, Agent, agent_with(None), read).await;
        let parts = t.take_more_results();
        assert!(parts.iter().any(|p| matches!(&p.outcome, Outcome::Error(_))), "{parts:?}");
        assert!(!t.snapshot().txn.expect("open").aborted(), "yours goes on");
        ok_by(&t, User, "INSERT INTO jnana_held VALUES (2)").await;
        typed_by(&t, User, read).await;
        assert!(t.snapshot().txn.expect("open").aborted());
        assert!(!t.take_more_results().is_empty());
        roll_back_held(&t).await;
        apply(&conn, "DROP TABLE jnana_held").await;
        step("close", conn.close()).await;
    });
}

/// "This transaction wrote" is the transaction's: a read of yours after an
/// agent's write, or a failed write of its own, marks nobody.
#[test]
fn live_t20_a_read_after_anothers_write_is_no_change() {
    use jnana_db::Runner::{Agent, User};
    if !enabled() {
        return;
    }
    block_on(async {
        for engine in Engine::ALL {
            let (conn, t) = held_terminal(engine).await;
            for sql in begins(engine).into_iter().chain(["INSERT INTO jnana_held VALUES (1)"]) {
                ok_by(&t, Agent, sql).await;
            }
            let one = if engine == Engine::Oracle { "SELECT 1 FROM dual" } else { "SELECT 1" };
            ok_by(&t, User, one).await;
            assert!(!t.persons_change_open(), "{engine:?}");
            failed(typed_as(&t, Agent, agent_with(None), "INSERT INTO jnana_held VALUES ('x')").await);
            ok_by(&t, User, one).await;
            assert!(!t.persons_change_open(), "{engine:?}: after a failed write");
            assert!(!t.snapshot().txn.expect("open").uncounted(), "{engine:?}");
            roll_back_held(&t).await;
            apply(&conn, "DROP TABLE jnana_held").await;
            step("close", conn.close()).await;
        }
    });
}

/// R1: a card's word is for its statement and its door, once.
#[test]
fn live_t84_a_word_is_for_one_statement_once() {
    use jnana_db::Runner::{Agent, User};
    use jnana_db::{Verdict, Word::Once};
    if !enabled() {
        return;
    }
    block_on(async {
        for engine in Engine::ALL {
            let (conn, t) = held_terminal(engine).await;
            for sql in begins(engine).into_iter().chain(["INSERT INTO jnana_held VALUES (1)"]) {
                ok_by(&t, User, sql).await;
            }
            let Verdict::NeedsWord(asked) = t.judge("COMMIT", &agent_with(None)) else { panic!("{engine:?}") };
            let word = agent_with(Some(Once(asked.seen)));
            let out = typed_as(&t, Agent, word.clone(), "ROLLBACK").await;
            assert!(needs_word(&out), "{engine:?}: another statement: {out:?}");
            ok_by(&t, User, "SELECT id FROM jnana_held").await;
            let out = typed_as(&t, Agent, word.clone(), "COMMIT").await;
            assert!(!matches!(out, Outcome::Error(_) | Outcome::Unknown(_)), "{engine:?}: {out:?}");
            for sql in begins(engine).into_iter().chain(["INSERT INTO jnana_held VALUES (2)"]) {
                ok_by(&t, User, sql).await;
            }
            let out = typed_as(&t, Agent, word, "COMMIT").await;
            assert!(needs_word(&out), "{engine:?}: used up: {out:?}");
            roll_back_held(&t).await;
            apply(&conn, "DROP TABLE jnana_held").await;
            step("close", conn.close()).await;
        }
    });
}

/// R2: an agent's `wait_transaction` rollback is judged under the run lock,
/// also while your statement waits for a row's lock.
#[test]
fn live_t35_an_agents_rollback_waits_for_what_you_run_and_is_refused() {
    use jnana_db::Runner::User;
    if !enabled() {
        return;
    }
    block_on(async {
        let (conn, t) = held_terminal(Engine::Postgres).await;
        done(&conn, "INSERT INTO jnana_held VALUES (1)").await;
        commit_open(&conn).await;
        let other = connected(Engine::Postgres).await;
        script(&other, "BEGIN", 10).await;
        script(&other, "UPDATE jnana_held SET id = id", 10).await;
        ok_by(&t, User, "BEGIN").await;
        let txn = t.snapshot().txn.expect("open").id;
        let yours = typed_by(&t, User, "UPDATE jnana_held SET id = id");
        let agents = async {
            tokio::time::sleep(Duration::from_millis(500)).await;
            t.rollback_for(txn, &agent_with(None)).await
        };
        let release = async {
            tokio::time::sleep(Duration::from_millis(1000)).await;
            commit_open(&other).await;
        };
        let (out, refused, ()) = tokio::join!(yours, agents, release);
        assert!(!matches!(out, Outcome::Error(_)), "{out:?}");
        assert!(refused.is_err(), "{refused:?}");
        assert!(t.persons_change_open());
        roll_back_held(&t).await;
        step("close", other.close()).await;
        apply(&conn, "DROP TABLE jnana_held").await;
        commit_open(&conn).await;
        step("close", conn.close()).await;
    });
}

/// R3, R4, R5: what MySQL reads as a COMMIT or ROLLBACK, whatever it looks
/// like, and what a function in your SET may have written.
#[test]
fn live_t80_what_mysql_ends_a_transaction_by() {
    use jnana_db::Runner::{Agent, User};
    use jnana_db::Word::Always;
    if !enabled() {
        return;
    }
    block_on(async {
        let (conn, t) = held_terminal(Engine::MySql).await;
        // R4: nothing but a SET, by a function.
        ok_by(&t, User, "START TRANSACTION").await;
        ok_by(&t, User, "SET @id = LAST_INSERT_ID(1)").await;
        assert!(t.persons_change_open(), "what it may have written is yours");
        roll_back_held(&t).await;
        // R3.
        ok_by(&t, User, "SET autocommit = 0").await;
        ok_by(&t, User, "INSERT INTO jnana_held VALUES (1)").await;
        let out = typed_as(&t, Agent, agent_with(None), "SET autocommit = 1").await;
        assert!(matches!(out, Outcome::Error(_)), "{out:?}");
        assert!(t.persons_change_open(), "not committed");
        // R5.
        for sql in ["/*! COMMIT */ WORK", "/*! ROLLBACK */", "KILL CONNECTION_ID()"] {
            let out = typed_as(&t, Agent, agent_with(None), sql).await;
            assert!(matches!(out, Outcome::Error(_)), "{sql}: {out:?}");
            assert!(t.persons_change_open(), "{sql}");
        }
        let out = typed_as(&t, Agent, agent_with(Some(Always)), "/*! ROLLBACK */").await;
        assert!(needs_word(&out), "{out:?}");
        roll_back_held(&t).await;
        apply(&conn, "DROP TABLE jnana_held").await;
        step("close", conn.close()).await;
    });
}

/// T72: a procedure that commits and then writes leaves a transaction open:
/// not the one you had, and nothing says that your change is still in it.
#[test]
fn live_t72_a_procedure_that_commits_and_writes_on_is_seen() {
    use jnana_db::Runner::User;
    if !enabled() {
        return;
    }
    block_on(async {
        for engine in [Engine::MySql, Engine::Oracle] {
            let (conn, t) = held_terminal(engine).await;
            apply(&conn, "DROP PROCEDURE jnana_held_on").await;
            let create = if engine == Engine::Oracle {
                "CREATE PROCEDURE jnana_held_on AS BEGIN COMMIT; INSERT INTO jnana_held VALUES (2); END;"
            } else {
                "CREATE PROCEDURE jnana_held_on() BEGIN COMMIT; START TRANSACTION; INSERT INTO jnana_held VALUES (2); END"
            };
            done(&conn, create).await;
            commit_open(&conn).await;
            for sql in begins(engine).into_iter().chain(["INSERT INTO jnana_held VALUES (1)"]) {
                ok_by(&t, User, sql).await;
            }
            let before = t.snapshot().txn.expect("open").id;
            let call = if engine == Engine::Oracle { "BEGIN jnana_held_on; END;" } else { "CALL jnana_held_on()" };
            ok_by(&t, User, call).await;
            let now = t.snapshot().txn.expect("another one is open");
            assert_ne!(now.id, before, "{engine:?}");
            assert!(now.uncounted(), "{engine:?}");
            assert!(!now.writes.to_vec().iter().any(|s| s.contains("VALUES (1)")), "{engine:?}");
            roll_back_held(&t).await;
            done(&conn, "DROP PROCEDURE jnana_held_on").await;
            apply(&conn, "DROP TABLE jnana_held").await;
            commit_open(&conn).await;
            step("close", conn.close()).await;
        }
    });
}

/// T07, #268: on Oracle rows you lock are a transaction of yours, which no
/// agent rolls back.
#[test]
fn live_t07_oracle_rows_you_lock_are_a_transaction_of_yours() {
    use jnana_db::Runner::{Agent, User};
    if !enabled() {
        return;
    }
    block_on(async {
        let (conn, t) = held_terminal(Engine::Oracle).await;
        done(&conn, "INSERT INTO jnana_held VALUES (1)").await;
        commit_open(&conn).await;
        ok_by(&t, User, "SELECT id FROM jnana_held FOR UPDATE").await;
        assert!(t.snapshot().txn.is_some() && t.persons_change_open());
        let out = typed_as(&t, Agent, agent_with(None), "ROLLBACK").await;
        assert!(needs_word(&out), "{out:?}");
        roll_back_held(&t).await;
        apply(&conn, "DROP TABLE jnana_held").await;
        commit_open(&conn).await;
        step("close", conn.close()).await;
    });
}

/// #286: a write whose rows run past the row limit is read to its end, never
/// cancelled: what is shown as done is on the server.
#[test]
fn live_286_a_write_cut_at_the_row_limit_stays_done() {
    use jnana_db::Runner::User;
    if !enabled() {
        return;
    }
    block_on(async {
        let (conn, t) = held_terminal(Engine::Postgres).await;
        apply(&conn, "DROP TABLE IF EXISTS jnana_wide").await;
        done(&conn, "CREATE TABLE jnana_wide (n int, pad text)").await;
        done(&conn, "INSERT INTO jnana_wide SELECT g, repeat('x', 4000) FROM generate_series(1, 3000) g").await;
        done(&conn, "CREATE OR REPLACE FUNCTION jnana_wide_bump(k int) RETURNS text LANGUAGE sql AS 'UPDATE jnana_wide SET n = n + 10000 WHERE n = k; SELECT repeat(''y'', 4000)'").await;
        commit_open(&conn).await;
        // `typed_by` keeps 100 rows.
        ok_by(&t, User, "UPDATE jnana_wide SET n = n + 1 WHERE n > 0 RETURNING *").await;
        ok_by(&t, User, "SELECT jnana_wide_bump(g + 1) FROM generate_series(1, 3000) g").await;
        let got = one(&conn, "SELECT count(*) FROM jnana_wide WHERE n > 10000", 5).await;
        assert_eq!(rows(&got).cell(0, 0), Some("3000"), "{got:?}");
        commit_open(&conn).await;
        done(&conn, "DROP FUNCTION jnana_wide_bump(int)").await;
        done(&conn, "DROP TABLE jnana_wide").await;
        apply(&conn, "DROP TABLE jnana_held").await;
        commit_open(&conn).await;
        step("close", conn.close()).await;
    });
}

/// T97: what you only read in the agent's is nothing of yours.
#[test]
fn live_t97_your_count_in_the_agents_raises_no_door() {
    use jnana_db::Runner::{Agent, User};
    if !enabled() {
        return;
    }
    block_on(async {
        for engine in Engine::ALL {
            let (conn, t) = held_terminal(engine).await;
            for sql in begins(engine).into_iter().chain(["INSERT INTO jnana_held VALUES (1)"]) {
                let out = typed_as(&t, Agent, agent_with(None), sql).await;
                assert!(!matches!(out, Outcome::Error(_)), "{engine:?} {sql}: {out:?}");
            }
            ok_by(&t, User, "SELECT count(*) FROM jnana_held").await;
            let out = typed_as(&t, Agent, agent_with(None), "COMMIT").await;
            assert!(!matches!(out, Outcome::Error(_) | Outcome::Unknown(_)), "{engine:?}: {out:?}");
            apply(&conn, "DROP TABLE jnana_held").await;
            step("close", conn.close()).await;
        }
    });
}

/// T92, T93: back to a savepoint goes while only its own came after it.
#[test]
fn live_t92_t93_a_savepoint_with_something_of_yours_behind_it() {
    use jnana_db::Runner::{Agent, User};
    if !enabled() {
        return;
    }
    block_on(async {
        for engine in Engine::ALL {
            let (conn, t) = held_terminal(engine).await;
            for sql in begins(engine).into_iter().chain(["INSERT INTO jnana_held VALUES (1)"]) {
                ok_by(&t, User, sql).await;
            }
            for sql in ["SAVEPOINT theirs", "INSERT INTO jnana_held VALUES (2)", "ROLLBACK TO SAVEPOINT theirs"] {
                let out = typed_as(&t, Agent, agent_with(None), sql).await;
                assert!(!matches!(out, Outcome::Error(_)), "{engine:?} {sql}: {out:?}");
            }
            ok_by(&t, User, "INSERT INTO jnana_held VALUES (3)").await;
            let out = typed_as(&t, Agent, agent_with(Some(jnana_db::Word::Always)), "ROLLBACK TO SAVEPOINT theirs").await;
            assert!(needs_word(&out), "{engine:?}: {out:?}");
            roll_back_held(&t).await;
            apply(&conn, "DROP TABLE jnana_held").await;
            step("close", conn.close()).await;
        }
    });
}

/// A savepoint you set before the first write is yours all the same.
#[test]
fn live_t66_your_savepoint_before_any_write() {
    use jnana_db::Runner::{Agent, User};
    if !enabled() {
        return;
    }
    block_on(async {
        for engine in Engine::ALL {
            let (conn, t) = held_terminal(engine).await;
            for sql in begins(engine).into_iter().chain(["SAVEPOINT mine"]) {
                ok_by(&t, User, sql).await;
            }
            let said = failed(typed_by(&t, Agent, "SAVEPOINT mine").await);
            assert!(said.starts_with("Not run"), "{engine:?}: {said}");
            roll_back_held(&t).await;
            apply(&conn, "DROP TABLE jnana_held").await;
            step("close", conn.close()).await;
        }
    });
}

/// T63, T79: an agent's BEGIN or COMMIT that the server refuses costs
/// nothing else, on PostgreSQL where any failure would break the whole.
#[test]
fn live_t63_a_refused_begin_or_commit_of_an_agents_costs_nothing() {
    use jnana_db::Runner::{Agent, User};
    if !enabled() {
        return;
    }
    block_on(async {
        let (conn, t) = held_terminal(Engine::Postgres).await;
        // Nothing of yours but a read: no door, the savepoint alone.
        for sql in ["BEGIN", "SELECT 1"] {
            ok_by(&t, User, sql).await;
        }
        for sql in ["BEGIN ISOLATION LEVEL SERIALIZABLE", "COMMIT NOW"] {
            failed(typed_as(&t, Agent, agent_with(None), sql).await);
            assert!(!t.snapshot().txn.expect("open").aborted(), "{sql}");
        }
        // With a change of yours the doors keep both from going.
        ok_by(&t, User, "INSERT INTO jnana_held VALUES (1)").await;
        for sql in ["BEGIN ISOLATION LEVEL SERIALIZABLE", "COMMIT NOW"] {
            failed(typed_as(&t, Agent, agent_with(None), sql).await);
        }
        ok_by(&t, User, "INSERT INTO jnana_held VALUES (2)").await;
        assert_eq!(held_by(&t).2, 2);
        roll_back_held(&t).await;
        apply(&conn, "DROP TABLE jnana_held").await;
        step("close", conn.close()).await;
    });
}

/// T82: a rule checked at COMMIT that the agent's row breaks doesn't take
/// your rows with it, and checking it leaves the rules deferred as they
/// were: your next such row is still taken.
#[test]
fn live_t82_a_deferred_rule_costs_you_nothing() {
    use jnana_db::Runner::{Agent, User};
    if !enabled() {
        return;
    }
    block_on(async {
        for engine in [Engine::Postgres, Engine::Oracle] {
            let (conn, t) = held_terminal(engine).await;
            apply(&conn, "DROP TABLE jnana_deferred").await;
            let create = if engine == Engine::Oracle {
                "CREATE TABLE jnana_deferred (id NUMBER PRIMARY KEY, ref NUMBER REFERENCES jnana_deferred DEFERRABLE INITIALLY DEFERRED)"
            } else {
                "CREATE TABLE jnana_deferred (id int PRIMARY KEY, ref int REFERENCES jnana_deferred DEFERRABLE INITIALLY DEFERRED)"
            };
            done(&conn, create).await;
            commit_open(&conn).await;
            for sql in begins(engine).into_iter().chain(["INSERT INTO jnana_deferred VALUES (1, NULL)"]) {
                ok_by(&t, User, sql).await;
            }
            let out = typed_as(&t, Agent, agent_with(None), "INSERT INTO jnana_deferred VALUES (2, 99)").await;
            assert!(!matches!(out, Outcome::Error(_)), "{engine:?}: {out:?}");
            let said = failed(typed_as(&t, Agent, agent_with(Some(jnana_db::Word::Always)), "COMMIT").await);
            assert!(said.starts_with("Not committed"), "{engine:?}: {said}");
            let txn = t.snapshot().txn.expect("still open");
            assert!(!txn.aborted(), "{engine:?}");
            assert_eq!(txn.writes.len(), 2, "{engine:?}");
            ok_by(&t, User, "INSERT INTO jnana_deferred VALUES (3, 98)").await;
            roll_back_held(&t).await;
            apply(&conn, "DROP TABLE jnana_deferred").await;
            apply(&conn, "DROP TABLE jnana_held").await;
            commit_open(&conn).await;
            step("close", conn.close()).await;
        }
    });
}

/// #284: MariaDB's "Record has changed since last read" rolls back the whole
/// transaction, savepoints too: said at once with your statements to run
/// again, also where you had only locked or read.
#[test]
fn live_284_mariadb_a_changed_row_rolls_back_all_and_is_said() {
    use jnana_db::Runner::User;
    if !enabled() {
        return;
    }
    block_on(async {
        let (conn, t) = held_terminal(Engine::MySql).await;
        let set = typed_by(&t, User, "SET SESSION innodb_snapshot_isolation = ON").await;
        if !conn.server_info().version.contains("MariaDB") || matches!(set, Outcome::Error(_)) {
            eprintln!("skipped: innodb_snapshot_isolation is MariaDB's");
            apply(&conn, "DROP TABLE jnana_held").await;
            step("close", conn.close()).await;
            return;
        }
        done(&conn, "INSERT INTO jnana_held VALUES (1)").await;
        commit_open(&conn).await;
        let other = connected(Engine::MySql).await;
        for wrote in [true, false] {
            for sql in ["START TRANSACTION", "SELECT id FROM jnana_held", "SAVEPOINT a"] {
                ok_by(&t, User, sql).await;
            }
            if wrote {
                ok_by(&t, User, "INSERT INTO jnana_held VALUES (10)").await;
            }
            done(&other, "UPDATE jnana_held SET id = id + 1 WHERE id < 10").await;
            commit_open(&other).await;
            let said = failed(typed_by(&t, User, "SELECT id FROM jnana_held WHERE id < 10 FOR UPDATE").await);
            assert!(said.starts_with("ERROR 1020"), "{said}");
            assert!(t.snapshot().txn.is_none(), "{said}");
            if wrote {
                assert!(said.contains("Your 1 change is lost") && said.contains("VALUES (10)"), "{said}");
            }
        }
        step("close", other.close()).await;
        apply(&conn, "DROP TABLE jnana_held").await;
        step("close", conn.close()).await;
    });
}

/// T71, T72: a CALL that may hide an end needs your word over your change,
/// and one that fails half way says that its changes may be there.
#[test]
fn live_t71_t72_an_agents_call_that_fails_half_way() {
    use jnana_db::Runner::{Agent, User};
    if !enabled() {
        return;
    }
    block_on(async {
        let (conn, t) = held_terminal(Engine::MySql).await;
        apply(&conn, "DROP PROCEDURE IF EXISTS jnana_held_half").await;
        done(&conn, "CREATE PROCEDURE jnana_held_half() BEGIN INSERT INTO jnana_held VALUES (2); SIGNAL SQLSTATE '45000'; END").await;
        commit_open(&conn).await;
        for sql in ["START TRANSACTION", "INSERT INTO jnana_held VALUES (1)"] {
            ok_by(&t, User, sql).await;
        }
        let out = typed_as(&t, Agent, agent_with(None), "CALL jnana_held_half()").await;
        assert!(needs_word(&out), "{out:?}");
        let said = failed(typed_as(&t, Agent, agent_with(Some(jnana_db::Word::Always)), "CALL jnana_held_half()").await);
        assert!(said.contains("may still be in the transaction"), "{said}");
        assert!(t.persons_change_open());
        assert!(t.snapshot().txn.expect("open").uncounted());
        roll_back_held(&t).await;
        done(&conn, "DROP PROCEDURE jnana_held_half").await;
        apply(&conn, "DROP TABLE jnana_held").await;
        commit_open(&conn).await;
        step("close", conn.close()).await;
    });
}

/// T68, T69: you stop the agent's statement: only it ends, yours stays.
#[test]
fn live_t69_stopping_an_agents_statement_keeps_yours() {
    use jnana_db::Runner::User;
    if !enabled() {
        return;
    }
    block_on(async {
        for engine in [Engine::Postgres, Engine::MySql] {
            let (conn, t) = held_terminal(engine).await;
            for sql in begins(engine).into_iter().chain(["INSERT INTO jnana_held VALUES (1)"]) {
                ok_by(&t, User, sql).await;
            }
            let slow = if engine == Engine::Postgres { "SELECT pg_sleep(20)" } else { "SELECT SLEEP(20)" };
            t.set_runner(jnana_db::Runner::Agent);
            let (handle, done) = t.start_console_typed(slow, None, 10, RunRequest::of(agent_with(None)));
            let stop = async {
                tokio::time::sleep(Duration::from_millis(800)).await;
                step("cancel", handle.cancel()).await.expect("cancel");
            };
            let (_, ran) = tokio::join!(stop, step(slow, done));
            drop(ran);
            let txn = t.snapshot().txn.expect("yours is open");
            assert!(!txn.aborted(), "{engine:?}");
            assert_eq!(txn.writes.len(), 1, "{engine:?}");
            ok_by(&t, User, "INSERT INTO jnana_held VALUES (2)").await;
            roll_back_held(&t).await;
            apply(&conn, "DROP TABLE jnana_held").await;
            step("close", conn.close()).await;
        }
    });
}

/// A compound statement and a `DELIMITER` script, as typed.
#[test]
fn live_mariadb_compound_statements_and_delimiter() {
    if !enabled() {
        return;
    }
    block_on(async {
        let conn = connected(Engine::MySql).await;
        if !conn.server_info().version.starts_with("MariaDB") {
            eprintln!("skipped: BEGIN NOT ATOMIC is MariaDB's");
            return;
        }
        // Its result set, then the block's closing OK.
        let got = script(&conn, "begin not atomic declare x int default 1; select x + 1; end;", 10).await;
        assert_eq!(rows(&got[0]).cell(0, 0), Some("2"), "{got:?}");
        commit_open(&conn).await;
        let got = script(
            &conn,
            "DROP PROCEDURE IF EXISTS jnana_delim;\n\
             DELIMITER //\n\
             CREATE PROCEDURE jnana_delim() BEGIN SELECT 'a;//b' AS v; END //\n\
             DELIMITER ;\n\
             CALL jnana_delim();\n\
             DROP PROCEDURE jnana_delim;",
            10,
        )
        .await;
        commit_open(&conn).await;
        assert!(got.iter().all(|r| !matches!(r.outcome, Outcome::Error(_))), "{got:?}");
        assert!(got.iter().any(|r| matches!(&r.outcome, Outcome::Rows(rs) if rs.cell(0, 0) == Some("a;//b"))), "{got:?}");
        step("close", conn.close()).await;
    });
}

/// What the person may have written is theirs to keep, also when no write
/// was counted: a function behind a SELECT, and a CALL that fails part-way.
#[test]
fn live_a_hidden_or_half_done_write_of_the_persons_counts_as_their_change() {
    if !enabled() {
        return;
    }
    block_on(async {
        let conn = connected(Engine::Postgres).await;
        done(&conn, "DROP TABLE IF EXISTS jnana_theirs").await;
        done(&conn, "CREATE TABLE jnana_theirs (id int)").await;
        done(&conn, "CREATE OR REPLACE FUNCTION jnana_theirs_f() RETURNS int LANGUAGE sql AS 'INSERT INTO jnana_theirs VALUES (1) RETURNING 1'").await;
        commit_open(&conn).await;
        script(&conn, "BEGIN", 10).await;
        assert!(!conn.sessions()[0].persons_change_open(), "nothing written yet");
        script(&conn, "SELECT jnana_theirs_f()", 10).await;
        assert!(conn.sessions()[0].persons_change_open(), "the function wrote");
        let t = conn.snapshot().txn.expect("open").id;
        step("roll back", conn.rollback(t)).await.expect("rollback");
        done(&conn, "DROP FUNCTION jnana_theirs_f()").await;
        done(&conn, "DROP TABLE jnana_theirs").await;
        commit_open(&conn).await;
        step("close", conn.close()).await;

        let conn = connected(Engine::MySql).await;
        done(&conn, "DROP PROCEDURE IF EXISTS jnana_theirs_half").await;
        done(&conn, "DROP TABLE IF EXISTS jnana_theirs").await;
        done(&conn, "CREATE TABLE jnana_theirs (id int)").await;
        done(&conn, "CREATE PROCEDURE jnana_theirs_half() BEGIN INSERT INTO jnana_theirs VALUES (1); SIGNAL SQLSTATE '45000'; END").await;
        commit_open(&conn).await;
        script(&conn, "START TRANSACTION", 10).await;
        let got = script(&conn, "CALL jnana_theirs_half()", 10).await;
        assert!(matches!(got[0].outcome, Outcome::Error(_)), "{got:?}");
        assert!(conn.sessions()[0].persons_change_open(), "its insert is in the transaction");
        let t = conn.snapshot().txn.expect("open").id;
        step("roll back", conn.rollback(t)).await.expect("rollback");
        done(&conn, "DROP PROCEDURE jnana_theirs_half").await;
        done(&conn, "DROP TABLE jnana_theirs").await;
        commit_open(&conn).await;
        step("close", conn.close()).await;
    });
}

/// One statement in terminal `t`, run by `who`, confirmed where the gate
/// asks. It may fail: the caller looks.
async fn typed_by(t: &jnana_db::console::TerminalSession, who: jnana_db::Runner, sql: &str) -> Outcome {
    let said = match who {
        jnana_db::Runner::Agent => jnana_db::Who::Agent(None),
        jnana_db::Runner::User => jnana_db::Who::You,
    };
    typed_as(t, who, said, sql).await
}

/// [`typed_by`] with the request's own say of who it is for.
async fn typed_as(t: &jnana_db::console::TerminalSession, who: jnana_db::Runner, said: jnana_db::Who, sql: &str) -> Outcome {
    t.set_runner(who);
    let (handle, done) = t.start_console_typed(sql, None, 100, RunRequest::of(said.clone()));
    let mut ran = step(sql, done).await.expect("the run ran");
    drop(handle);
    if let Gated::NeedsConfirmation(c) = ran {
        let (handle, done) = t.start_console_typed(sql, None, 100, RunRequest { token: Some(c.token), ..RunRequest::of(said) });
        ran = step(sql, done).await.expect("the run ran");
        drop(handle);
    }
    match ran {
        Gated::Ran(r) => r.outcome,
        other => panic!("{sql}: {other:?}"),
    }
}

async fn ok_by(t: &jnana_db::console::TerminalSession, who: jnana_db::Runner, sql: &str) {
    let out = typed_by(t, who, sql).await;
    assert!(!matches!(out, Outcome::Error(_) | Outcome::Unknown(_)), "{sql}: {out:?}");
}

async fn the_persons_change_is_never_missed(engine: Engine) {
    use jnana_db::Runner::{Agent, User};
    let what = engine.label();
    let conn = connected(engine).await;
    let drop_all = async |conn: &Connection| {
        for sql in match engine {
            Engine::Postgres => &["DROP FUNCTION IF EXISTS jnana_who_f()", "DROP TABLE IF EXISTS jnana_who"][..],
            Engine::MySql => &["DROP FUNCTION IF EXISTS jnana_who_f", "DROP PROCEDURE IF EXISTS jnana_who_half", "DROP TABLE IF EXISTS jnana_who"][..],
            Engine::Oracle => &["DROP TABLE jnana_who"][..],
        } {
            // Not there yet is fine.
            apply(conn, sql).await;
        }
    };
    drop_all(&conn).await;
    done(&conn, "CREATE TABLE jnana_who (id int)").await;
    let agent = jnana_db::AgentSession { name: "jnana live test".into(), read_only: false, ask_writes: false };
    let defaults = jnana_db::console::ConsoleDefaults::native(engine);
    let t = step("open", conn.open_terminal_for(Borrower(9401), &defaults, Some(agent), Some("Qa31Bot"))).await.expect("open");
    let begin = match engine {
        Engine::Postgres => Some("BEGIN"),
        Engine::MySql => Some("START TRANSACTION"),
        Engine::Oracle => None,
    };
    let insert = "INSERT INTO jnana_who VALUES (1)";
    let fresh = async || {
        if let Some(open) = t.snapshot().txn {
            step("roll back", t.rollback(open.id)).await.expect("rollback");
        }
        if let Some(sql) = begin {
            ok_by(&t, Agent, sql).await;
        }
    };

    // The person, then the agent; and the other way round.
    fresh().await;
    ok_by(&t, User, insert).await;
    ok_by(&t, Agent, insert).await;
    assert!(t.persons_change_open(), "{what}: the person's, then the agent's");
    fresh().await;
    ok_by(&t, Agent, insert).await;
    assert!(!t.persons_change_open(), "{what}: the agent's own");
    ok_by(&t, User, insert).await;
    assert!(t.persons_change_open(), "{what}: the agent's, then the person's");

    // Ended either way, the next is the agent's alone.
    for commit in [true, false] {
        fresh().await;
        ok_by(&t, User, insert).await;
        let open = t.snapshot().txn.expect("open").id;
        match commit {
            true => step("commit", t.commit(open)).await.expect("commit"),
            false => step("rollback", t.rollback(open)).await.expect("rollback"),
        }
        fresh().await;
        ok_by(&t, Agent, insert).await;
        assert!(!t.persons_change_open(), "{what}: after commit {commit}");
    }

    // Back to a savepoint of the agent's: the person's stays.
    fresh().await;
    ok_by(&t, User, insert).await;
    ok_by(&t, Agent, "SAVEPOINT a").await;
    ok_by(&t, Agent, insert).await;
    ok_by(&t, Agent, "ROLLBACK TO SAVEPOINT a").await;
    assert!(t.persons_change_open(), "{what}: behind the savepoint");

    // A program that writes.
    let program = match engine {
        Engine::Postgres => "DO $$ BEGIN INSERT INTO jnana_who VALUES (2); END $$",
        Engine::MySql => "CALL jnana_who_half()",
        Engine::Oracle => "BEGIN INSERT INTO jnana_who VALUES (2); END;",
    };
    if engine == Engine::MySql {
        // Fails part-way: its insert stays in the transaction.
        done(&conn, "CREATE PROCEDURE jnana_who_half() BEGIN INSERT INTO jnana_who VALUES (2); SIGNAL SQLSTATE '45000'; END").await;
    }
    fresh().await;
    let out = typed_by(&t, User, program).await;
    assert_eq!(matches!(out, Outcome::Error(_)), engine == Engine::MySql, "{what}: {out:?}");
    assert!(t.persons_change_open(), "{what}: a program's write");

    // A write behind a read.
    match engine {
        Engine::Postgres => {
            done(&conn, "CREATE FUNCTION jnana_who_f() RETURNS int LANGUAGE sql AS 'INSERT INTO jnana_who VALUES (3) RETURNING 1'").await;
            fresh().await;
            ok_by(&t, User, "SELECT jnana_who_f()").await;
            assert!(t.persons_change_open(), "{what}: a function in a SELECT");
            fresh().await;
            ok_by(&t, User, "WITH added AS (INSERT INTO jnana_who VALUES (4) RETURNING id) SELECT id FROM added").await;
            assert!(t.persons_change_open(), "{what}: WITH … INSERT");
        }
        Engine::MySql => {
            // A writing function may need log_bin_trust_function_creators.
            let made = apply(&conn, "CREATE FUNCTION jnana_who_f() RETURNS int MODIFIES SQL DATA BEGIN INSERT INTO jnana_who VALUES (3); RETURN 1; END").await;
            if matches!(made.outcome, Outcome::Error(_)) {
                eprintln!("{what}: skipped the writing function: {made:?}");
            } else {
                fresh().await;
                ok_by(&t, User, "SELECT jnana_who_f()").await;
                assert!(t.persons_change_open(), "{what}: a function in a SELECT");
            }
        }
        // Oracle refuses a write from a SELECT (ORA-14551).
        Engine::Oracle => {}
    }

    if let Some(open) = t.snapshot().txn {
        step("roll back", t.rollback(open.id)).await.expect("rollback");
    }
    drop(t);
    drop_all(&conn).await;
    step("close", conn.close()).await;
}

#[test]
fn live_the_persons_change_in_an_agents_terminal_is_never_missed() {
    if !enabled() {
        return;
    }
    block_on(async {
        the_persons_change_is_never_missed(Engine::Postgres).await;
        the_persons_change_is_never_missed(Engine::MySql).await;
        if oracle_up() {
            the_persons_change_is_never_missed(Engine::Oracle).await;
        }
    });
}

/// How many rows of `jnana_commit` hold `id`, as another connection sees it.
async fn committed_rows(other: &Connection, id: u32) -> String {
    count(other, &format!("SELECT count(*) FROM jnana_commit WHERE id = {id}")).await
}

/// A transaction that failed without Jnana knowing: the server answers
/// COMMIT with the tag ROLLBACK and no error, and that is never a commit,
/// however the COMMIT goes out.
#[cfg(feature = "test-support")]
#[test]
fn live_a_commit_answered_with_rollback_is_never_committed() {
    if !enabled() {
        return;
    }
    block_on(async {
        let other = connected(Engine::Postgres).await;
        done(&other, "DROP TABLE IF EXISTS jnana_commit").await;
        done(&other, "CREATE TABLE jnana_commit (id int)").await;
        let conn = connected(Engine::Postgres).await;
        let s = conn.sessions().remove(0);
        for (id, typed) in [(1, None), (2, Some("COMMIT")), (3, Some("END")), (4, Some("COMMIT AND CHAIN"))] {
            script(&conn, "BEGIN", 0).await;
            script(&conn, &format!("INSERT INTO jnana_commit VALUES ({id})"), 0).await;
            s.run_behind_jnana_for_test("SELECT 1/0").await;
            let said = match typed {
                None => {
                    let t = s.snapshot().txn.expect("open").id;
                    step("commit", s.commit(t)).await.expect_err("never committed").to_string()
                }
                Some(sql) => error(&one(&conn, sql, 0).await).to_string(),
            };
            assert!(said.starts_with("Nothing was committed"), "{typed:?}: {said}");
            assert_eq!(committed_rows(&other, id).await, "0", "{typed:?}");
            // COMMIT AND CHAIN leaves the next one open.
            if let Some(t) = s.snapshot().txn {
                step("roll back", s.rollback(t.id)).await.expect("rollback");
            }
        }
        // A terminal's own COMMIT.
        let defaults = jnana_db::console::ConsoleDefaults::native(Engine::Postgres);
        let t = step("open", conn.open_terminal(Borrower(9501), &defaults)).await.expect("open");
        ok_by(&t, jnana_db::Runner::User, "BEGIN").await;
        ok_by(&t, jnana_db::Runner::User, "INSERT INTO jnana_commit VALUES (5)").await;
        t.run_behind_jnana_for_test("SELECT 1/0").await;
        let out = typed_by(&t, jnana_db::Runner::User, "COMMIT").await;
        assert!(matches!(&out, Outcome::Error(e) if e.starts_with("Nothing was committed")), "{out:?}");
        assert_eq!(committed_rows(&other, 5).await, "0");
        drop(t);
        done(&other, "DROP TABLE jnana_commit").await;
        step("close", conn.close()).await;
        step("close", other.close()).await;
    });
}

/// Stop pressed about when a statement ends, many times over: a Commit that
/// is told as done left the row there, and one that isn't, didn't.
#[test]
fn live_a_late_cancel_never_loses_a_commit_silently() {
    if !enabled() {
        return;
    }
    block_on(async {
        let other = connected(Engine::Postgres).await;
        done(&other, "DROP TABLE IF EXISTS jnana_commit").await;
        done(&other, "CREATE TABLE jnana_commit (id int)").await;
        let conn = connected(Engine::Postgres).await;
        let s = conn.sessions().remove(0);
        for id in 0..300u32 {
            script(&conn, "BEGIN", 0).await;
            script(&conn, &format!("INSERT INTO jnana_commit VALUES ({id})"), 0).await;
            let (handle, ran) = s.start_script("SELECT pg_sleep(0.02)", 0, RunRequest::you());
            // From well before the answer to well after it.
            tokio::time::sleep(Duration::from_micros(15_000 + u64::from(id % 60) * 200)).await;
            let _ = step("cancel", handle.cancel()).await;
            let _ = step("the run", ran).await;
            drop(handle);
            let failed = s.snapshot().txn.is_some_and(|t| t.aborted());
            let t = s.snapshot().txn.expect("still the person's to end").id;
            let committed = step("commit", s.commit(t)).await;
            let there = committed_rows(&other, id).await;
            assert_eq!(committed.is_ok(), there == "1", "{id}: {committed:?}, {there} rows");
            assert!(committed.is_ok() || failed, "{id}: a transaction lost unseen");
        }
        done(&other, "DROP TABLE jnana_commit").await;
        step("close", conn.close()).await;
        step("close", other.close()).await;
    });
}

/// A procedure that ends the transaction inside itself leaves it unknown:
/// neither committed nor rolled back is ever said of it. One that does
/// neither leaves it open.
async fn a_procedure_that_ends_it_is_never_told_how(engine: Engine) {
    let what = engine.label();
    let conn = connected(engine).await;
    let call = |name: &str| match engine {
        Engine::Oracle => format!("BEGIN {name}; END;"),
        _ => format!("CALL {name}()"),
    };
    for sql in ["DROP PROCEDURE jnana_rb", "DROP PROCEDURE jnana_cm", "DROP PROCEDURE jnana_no", "DROP TABLE jnana_inside"] {
        apply(&conn, sql).await;
    }
    done(&conn, "CREATE TABLE jnana_inside (id int)").await;
    for (name, body) in [("jnana_rb", "ROLLBACK"), ("jnana_cm", "COMMIT"), ("jnana_no", "NULL")] {
        let sql = match engine {
            Engine::Oracle => format!("CREATE PROCEDURE {name} IS BEGIN {body}; END;"),
            _ => format!("CREATE PROCEDURE {name}() BEGIN {}; END", if body == "NULL" { "SELECT 1" } else { body }),
        };
        done(&conn, &sql).await;
    }
    for name in ["jnana_rb", "jnana_cm", "jnana_no"] {
        script(&conn, "INSERT INTO jnana_inside VALUES (1)", 0).await;
        let open = conn.snapshot().txn.expect("the insert waits for Commit").id;
        let mut events = conn.sessions().remove(0).events();
        let got = script(&conn, &call(name), 10).await;
        let seen = typed(&drain(&mut events));
        assert!(
            !seen.iter().any(|e| matches!(e, SessionEvent::TxnCommitted(_) | SessionEvent::TxnRolledBack { .. })),
            "{what} {name}: {seen:?}"
        );
        if name == "jnana_no" {
            assert_eq!(conn.snapshot().txn.map(|t| t.id), Some(open), "{what}: still open");
            step("roll back", conn.rollback(open)).await.expect("rollback");
            continue;
        }
        assert!(seen.iter().any(|e| matches!(e, SessionEvent::TxnEndedUnseen(t) if t.id == open)), "{what} {name}: {seen:?}");
        assert!(got.iter().any(|r| r.note.as_deref().is_some_and(|n| n.contains("unknown"))), "{what} {name}: {got:?}");
        assert!(conn.snapshot().txn.is_none(), "{what} {name}");
    }
    for sql in ["DROP PROCEDURE jnana_rb", "DROP PROCEDURE jnana_cm", "DROP PROCEDURE jnana_no", "DROP TABLE jnana_inside"] {
        done(&conn, sql).await;
    }
    step("close", conn.close()).await;
}

#[test]
fn live_a_transaction_a_procedure_ended_is_unknown() {
    if !enabled() {
        return;
    }
    block_on(async {
        a_procedure_that_ends_it_is_never_told_how(Engine::MySql).await;
        if oracle_up() {
            a_procedure_that_ends_it_is_never_told_how(Engine::Oracle).await;
        }
    });
}

/// A run that builds on a transaction is not sent once it was rolled back,
/// even queued behind the Roll back; after a commit it goes.
#[test]
fn live_a_run_that_builds_on_a_rolled_back_transaction_is_not_sent() {
    if !enabled() {
        return;
    }
    block_on(async {
        let mut p = profile(Engine::Postgres);
        p.confirm_commits = true;
        let conn = step("connect", Connection::open(p, ActivityLog::default())).await.expect("connect");
        apply(&conn, "DROP TABLE IF EXISTS jnana_needs").await;
        apply(&conn, "CREATE TABLE jnana_needs (a int)").await;
        let insert = "INSERT INTO jnana_needs VALUES (1)";

        one(&conn, insert, 10).await;
        let mine = conn.snapshot().txn.expect("waits for Commit").id;
        let needs = || RunRequest { needs_txn: Some(mine), ..RunRequest::you() };
        let (rolled_back, sent) = tokio::join!(step("roll back", conn.rollback(mine)), step("the next write", conn.run_script(insert, 10, needs())));
        rolled_back.expect("rolled back");
        assert_eq!(refusal(sent), RefuseReason::TxnGone);
        assert_eq!(conn.snapshot().txn.map(|t| t.id), None, "nothing new was opened");

        one(&conn, insert, 10).await;
        let mine = conn.snapshot().txn.expect("waits for Commit").id;
        step("commit", conn.commit(mine)).await.expect("commit");
        let after = step("after a commit", conn.run_script(insert, 10, RunRequest { needs_txn: Some(mine), ..RunRequest::you() })).await;
        assert!(matches!(after, Gated::Ran(_)), "{after:?}");

        commit_open(&conn).await;
        apply(&conn, "DROP TABLE jnana_needs").await;
        step("close", conn.close()).await;
    });
}

#[test]
fn live_lock_waits_name_the_blocker() {
    if !enabled() {
        return;
    }
    block_on(async {
        names_the_blocker(Engine::Postgres).await;
        names_the_blocker(Engine::MySql).await;
        if oracle_up() {
            names_the_blocker(Engine::Oracle).await;
        }
    });
}
