//! A frozen server (its socket open, nothing answering), against the local
//! PostgreSQL through a relay that stops passing bytes: every wait ends.
//! Run with `JNANA_LIVE_TESTS=1 cargo test -p jnana-db --test frozen_live`.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use jnana_db::{
    ActivityLog, ConnectError, ConnectErrorKind, Connection, ConnectionProfile, Engine, Gated, OpenSessionError, RunRequest, TlsMode,
    TxnError, limits,
};
use parking_lot::Mutex;
use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
use tokio::net::{TcpListener, TcpStream};

fn enabled() -> bool {
    let on = std::env::var("JNANA_LIVE_TESTS").is_ok_and(|v| v == "1");
    if !on {
        eprintln!("skipped: set JNANA_LIVE_TESTS=1 to run live database tests");
    }
    on
}

/// The limits are the process's: one test at a time.
static ALONE: Mutex<()> = Mutex::new(());

#[derive(Default)]
struct Ice {
    frozen: AtomicBool,
    /// Freezes when the client sends a chunk holding this.
    on: Mutex<Option<&'static str>>,
    /// Freezes once a chunk of the server's holding this has been passed on.
    after: Mutex<Option<&'static str>>,
    /// Slow, not frozen: the control session's messages take a second, and a
    /// cancelled statement's answer ten.
    slow: AtomicBool,
    /// The line of a statement with `pg_sleep` in it is dead: what the server
    /// answers on it is held, while every other line goes on.
    mute: AtomicBool,
    /// The connection the next cancel comes on is cut before it gets through:
    /// a control session that had died unnoticed.
    cut_lane: AtomicBool,
    /// How many connections through [`silent_relay`] the client still holds.
    lines: std::sync::atomic::AtomicUsize,
}

impl Ice {
    fn freeze(&self) {
        self.frozen.store(true, Ordering::SeqCst);
    }

    fn thaw(&self) {
        *self.on.lock() = None;
        self.frozen.store(false, Ordering::SeqCst);
    }
}

async fn pass(
    mut from: tokio::net::tcp::OwnedReadHalf,
    mut to: tokio::net::tcp::OwnedWriteHalf,
    ice: Arc<Ice>,
    client: bool,
    // Set once this connection has sent the statement [`Ice::mute`] is about.
    muted: Arc<AtomicBool>,
) {
    let mut buf = vec![0u8; 16 * 1024];
    // The control session, known from its first cancel: its later messages
    // carry no statement's text.
    let mut lane = false;
    while let Ok(n) = from.read(&mut buf).await {
        if n == 0 {
            break;
        }
        if ice.slow.load(Ordering::SeqCst) {
            let holds = |w: &str| buf[..n].windows(w.len()).any(|c| c == w.as_bytes());
            lane |= client && holds("pg_cancel_backend");
            if lane {
                tokio::time::sleep(Duration::from_secs(1)).await;
            } else if !client && holds("canceling statement") {
                tokio::time::sleep(Duration::from_secs(10)).await;
            }
        }
        if client && buf[..n].windows("pg_cancel_backend".len()).any(|c| c == b"pg_cancel_backend") && ice.cut_lane.swap(false, Ordering::SeqCst) {
            break;
        }
        let needle = *ice.on.lock();
        if client && needle.is_some_and(|w| buf[..n].windows(w.len()).any(|c| c == w.as_bytes())) {
            ice.freeze();
        }
        if ice.mute.load(Ordering::SeqCst) && client && buf[..n].windows("pg_sleep".len()).any(|c| c == b"pg_sleep") {
            muted.store(true, Ordering::SeqCst);
        }
        while !client && muted.load(Ordering::SeqCst) && ice.mute.load(Ordering::SeqCst) {
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        while ice.frozen.load(Ordering::SeqCst) {
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        if to.write_all(&buf[..n]).await.is_err() {
            break;
        }
        let said = *ice.after.lock();
        if !client && said.is_some_and(|w| buf[..n].windows(w.len()).any(|c| c == w.as_bytes())) {
            *ice.after.lock() = None;
            ice.freeze();
        }
    }
}

/// A relay to the local PostgreSQL, and the profile that goes through it.
async fn relay() -> (Arc<Ice>, ConnectionProfile) {
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("a port");
    let port = listener.local_addr().expect("an address").port();
    let ice = Arc::new(Ice::default());
    let shared = ice.clone();
    tokio::spawn(async move {
        while let Ok((client, _)) = listener.accept().await {
            let Ok(server) = TcpStream::connect("127.0.0.1:5432").await else { continue };
            let (cr, cw) = client.into_split();
            let (sr, sw) = server.into_split();
            let muted = Arc::new(AtomicBool::new(false));
            tokio::spawn(pass(cr, sw, shared.clone(), true, muted.clone()));
            tokio::spawn(pass(sr, cw, shared.clone(), false, muted));
        }
    });
    let mut p = ConnectionProfile::new(Engine::Postgres);
    p.name = "frozen".into();
    p.host = "127.0.0.1".into();
    p.port = port;
    p.user = "postgres".into();
    p.password = "jnana".into();
    p.database = "shop".into();
    p.tls_mode = TlsMode::Off;
    p.keep_alive = None;
    (ice, p)
}

async fn within<T>(secs: u64, what: &str, f: impl std::future::Future<Output = T>) -> T {
    tokio::time::timeout(Duration::from_secs(secs), f).await.unwrap_or_else(|_| panic!("{what}: still waiting after {secs} s"))
}

async fn open(p: ConnectionProfile) -> Arc<Connection> {
    within(30, "connect", Connection::open(p, ActivityLog::default())).await.expect("connects")
}

/// `BEGIN` on the connection's first session, and that session.
async fn begun(conn: &Connection) -> Arc<jnana_db::UserSession> {
    let s1 = conn.sessions().remove(0);
    let (handle, done) = s1.start_script("BEGIN", 0, RunRequest::default());
    let ran = within(30, "BEGIN", done).await.expect("the run ran");
    drop(handle);
    assert!(matches!(ran, Gated::Ran(_)));
    s1
}

fn run(test: impl std::future::Future<Output = ()>) {
    if !enabled() {
        return;
    }
    let _alone = ALONE.lock();
    jnana_db::runtime().block_on(test);
}

#[test]
fn stop_ends_a_commit_nothing_answers_and_its_outcome_is_unknown() {
    run(async {
        let (ice, p) = relay().await;
        let conn = open(p).await;
        let s1 = begun(&conn).await;
        let txn = s1.snapshot().txn.expect("open").id;
        ice.freeze();
        let session = s1.clone();
        let commit = tokio::spawn(async move { session.commit(txn).await });
        tokio::time::sleep(Duration::from_secs(1)).await;
        assert!(!commit.is_finished(), "a slow COMMIT has no limit of its own");
        // The first Stop only says what closing would cost.
        let first = within(10, "Stop", s1.stop()).await;
        assert!(
            matches!(&first, Err(jnana_db::CancelError::Unreached { costs: jnana_db::Closing::Commit })),
            "{first:?}"
        );
        assert!(!commit.is_finished(), "nothing is closed yet");
        // A second press counts only once the words have been up a second.
        tokio::time::sleep(Duration::from_millis(1100)).await;
        let _ = within(10, "Stop again", s1.stop()).await;
        let told = within(10, "COMMIT", commit).await.expect("the task");
        assert!(matches!(&told, Err(TxnError::Failed(m)) if m.starts_with("Outcome unknown.")), "{told:?}");
        ice.thaw();
        within(40, "close", conn.close()).await;
    });
}

#[test]
fn closing_does_not_wait_for_a_rollback_or_for_a_session_being_opened() {
    run(async {
        let (ice, p) = relay().await;
        let conn = open(p).await;
        let _s1 = begun(&conn).await;
        ice.freeze();
        let other = conn.clone();
        let opening = tokio::spawn(async move { other.open_session().await.map(|_| ()) });
        tokio::time::sleep(Duration::from_millis(500)).await;
        within(15, "close", conn.close()).await;
        let opened = within(5, "the open", opening).await.expect("the task");
        assert!(matches!(opened, Err(OpenSessionError::Closed)), "{opened:?}");
        ice.thaw();
    });
}

#[test]
fn a_reconnect_nothing_answers_ends_at_its_limit() {
    run(async {
        let (ice, p) = relay().await;
        let conn = open(p).await;
        let s1 = conn.sessions().remove(0);
        limits::RECONNECT.set(Duration::from_secs(2));
        ice.freeze();
        let started = Instant::now();
        let again = within(20, "reconnect", s1.reconnect_staged(|_, _| {})).await;
        // Back to the sum of the steps.
        limits::RECONNECT.set(Duration::ZERO);
        let e = again.expect_err("no answer");
        assert_eq!(e.kind, ConnectErrorKind::Timeout, "{e}");
        assert!(started.elapsed() < Duration::from_secs(10));
        ice.thaw();
        within(40, "close", conn.close()).await;
    });
}

#[test]
fn connecting_ends_when_the_first_schema_read_is_not_answered() {
    run(async {
        let (ice, p) = relay().await;
        // Only the schema read asks for this (sign-in reads current_schema).
        *ice.on.lock() = Some("current_setting('search_path')");
        limits::SESSION_STEP.set(Duration::from_secs(2));
        let connected = within(30, "connect", Connection::open(p, ActivityLog::default())).await;
        limits::SESSION_STEP.set(Duration::from_secs(20));
        ice.thaw();
        let e = connected.err().expect("no answer");
        let e = ConnectError::from_anyhow(&e).expect("a connect error");
        assert_eq!(e.kind, ConnectErrorKind::Timeout, "{e}");
    });
}

#[test]
fn a_schema_switch_nothing_answers_ends_and_keeps_the_transaction() {
    run(async {
        let (ice, p) = relay().await;
        let conn = open(p).await;
        let s1 = begun(&conn).await;
        let txn = s1.snapshot().txn.expect("open").id;
        limits::SESSION_STEP.set(Duration::from_secs(2));
        ice.freeze();
        let switched = within(20, "switch", s1.set_current_schema("pg_catalog")).await;
        limits::SESSION_STEP.set(Duration::from_secs(20));
        let e = switched.expect_err("no answer");
        assert!(e.is::<jnana_db::SchemaOwed>() && e.to_string().contains("not switched yet"), "{e}");
        assert_eq!(s1.snapshot().txn.map(|t| t.id), Some(txn), "kept");
        assert_ne!(s1.current_schema().as_deref(), Some("pg_catalog"), "not known to be switched");
        within(10, "the check of the link ends", s1.check_alive()).await;
        ice.thaw();
        within(40, "the late answer", s1.settle_schema()).await;
        assert_eq!(s1.current_schema().as_deref(), Some("pg_catalog"));
        assert_eq!(s1.snapshot().txn.map(|t| t.id), Some(txn), "still the same one");
        within(40, "close", conn.close()).await;
    });
}

#[test]
fn a_check_given_up_keeps_the_transaction_and_the_statements_result() {
    run(async {
        let (ice, p) = relay().await;
        let conn = open(p).await;
        let s1 = begun(&conn).await;
        let txn = s1.snapshot().txn.expect("open").id;
        limits::SESSION_STEP.set(Duration::from_secs(2));
        // The statement is answered; Jnana's schema read after it is not.
        *ice.on.lock() = Some("current_setting('search_path')");
        let (handle, done) = s1.start_script("SET search_path TO public", 0, RunRequest::default());
        let ran = within(20, "the run", done).await.expect("the run ran");
        drop(handle);
        limits::SESSION_STEP.set(Duration::from_secs(20));
        let Gated::Ran(results) = ran else { panic!("not run") };
        let note = results[0].note.clone().unwrap_or_default();
        assert!(note.contains("didn’t answer") && note.contains("transaction is kept"), "{note}");
        assert!(s1.snapshot().txn.is_some_and(|t| t.id == txn));
        ice.thaw();
        within(20, "COMMIT", s1.commit(txn)).await.expect("on the same connection");
        within(40, "close", conn.close()).await;
    });
}

/// The local server of `engine` behind a relay, pinging every 2 s when idle.
async fn silent_relay(engine: Engine) -> (Arc<Ice>, ConnectionProfile, ConnectionProfile) {
    let mut direct = ConnectionProfile::new(engine);
    direct.host = "127.0.0.1".into();
    direct.tls_mode = TlsMode::Off;
    let (user, password, database, port) = match engine {
        Engine::Postgres => ("postgres", "jnana", "shop", 5432),
        Engine::MySql => ("jnana", "jnana", "shop", 3306),
        Engine::Oracle => ("jnana", "jnana", "FREEPDB1", 1521),
    };
    (direct.user, direct.password, direct.database, direct.port) = (user.into(), password.into(), database.into(), port);
    direct.name = "direct".into();
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("a port");
    let mut relayed = direct.clone();
    relayed.name = "silent".into();
    relayed.port = listener.local_addr().expect("an address").port();
    relayed.keep_alive = Some(Duration::from_secs(2));
    let ice = Arc::new(Ice::default());
    let shared = ice.clone();
    tokio::spawn(async move {
        while let Ok((client, _)) = listener.accept().await {
            let Ok(server) = TcpStream::connect(("127.0.0.1", port)).await else { continue };
            let (cr, cw) = client.into_split();
            let (sr, sw) = server.into_split();
            let muted = Arc::new(AtomicBool::new(false));
            shared.lines.fetch_add(1, Ordering::SeqCst);
            let (of, asked) = (shared.clone(), muted.clone());
            tokio::spawn(async move {
                pass(cr, sw, of.clone(), true, asked).await;
                of.lines.fetch_sub(1, Ordering::SeqCst);
            });
            tokio::spawn(pass(sr, cw, shared.clone(), false, muted));
        }
    });
    (ice, relayed, direct)
}

/// One statement on `session`, which must run.
async fn ran(session: &Arc<jnana_db::UserSession>, sql: &str) -> Vec<jnana_db::StatementResult> {
    ran_within(30, session, sql).await
}

/// [`ran`], with a limit of its own.
async fn ran_within(secs: u64, session: &Arc<jnana_db::UserSession>, sql: &str) -> Vec<jnana_db::StatementResult> {
    let (handle, done) = session.start_script(sql, 10, RunRequest::default());
    let ran = within(secs, sql, done).await.expect("the run ran");
    drop(handle);
    match ran {
        Gated::Ran(results) => results,
        Gated::NeedsConfirmation(c) => {
            let (handle, done) = session.start_script(sql, 10, RunRequest::with_token(Some(c.token)));
            let again = within(secs, sql, done).await.expect("the run ran");
            drop(handle);
            match again {
                Gated::Ran(results) => results,
                other => panic!("{sql}: {other:?}"),
            }
        }
        other => panic!("{sql}: {other:?}"),
    }
}

/// The first session, held as a tab holds it.
async fn held(conn: &Connection) -> Arc<jnana_db::UserSession> {
    let lease = conn.acquire(jnana_db::Borrower(1)).await.expect("the tab's session");
    let session = (*lease).clone();
    std::mem::forget(lease);
    session
}

/// Drops `table` for good, once nothing on the server holds it: a statement
/// left running there can take a minute to end.
async fn dropped(session: &Arc<jnana_db::UserSession>, table: &str) {
    ran_within(90, session, &format!("DROP TABLE IF EXISTS {table}")).await;
    if let Some(t) = session.snapshot().txn {
        within(30, "commit the drop", session.commit(t.id)).await.expect("commits");
    }
}

/// A fresh table of this name on `s1`, and one row inserted, not committed.
async fn a_change_in(s1: &Arc<jnana_db::UserSession>, table: &str) {
    dropped(s1, table).await;
    ran(s1, &format!("CREATE TABLE {table} (id int)")).await;
    if let Some(t) = s1.snapshot().txn {
        within(30, "commit the table", s1.commit(t.id)).await.expect("commits");
    }
    ran(s1, &format!("INSERT INTO {table} VALUES (1)")).await;
    assert!(s1.snapshot().txn.is_some(), "the insert waits for Commit");
}

/// A session of `conn` with a change open, in a table no other call uses: a
/// statement one test leaves running holds its table's lock.
async fn with_a_change(conn: &Connection) -> (Arc<jnana_db::UserSession>, String) {
    static CALLS: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    let table = format!("jnana_tt_silent_{}_{}", std::process::id(), CALLS.fetch_add(1, Ordering::SeqCst));
    let s1 = held(conn).await;
    a_change_in(&s1, &table).await;
    (s1, table)
}

async fn a_change_outlives_25_s_of_silence(engine: Engine) {
    let (ice, p, direct) = silent_relay(engine).await;
    let conn = open(p).await;
    let (s1, table) = with_a_change(&conn).await;
    ice.freeze();
    tokio::time::sleep(Duration::from_secs(25)).await;
    assert_eq!(s1.snapshot().link, jnana_db::Link::Connected, "{engine:?}: silence proves nothing");
    let txn = s1.snapshot().txn.expect("the change is still open").id;
    ice.thaw();
    tokio::time::sleep(Duration::from_secs(2)).await;
    within(30, "commit", s1.commit(txn)).await.expect("commits");
    let other = open(direct).await;
    let o1 = other.sessions().remove(0);
    let seen = ran(&o1, &format!("SELECT COUNT(*) FROM {table}")).await;
    assert!(matches!(&seen[0].outcome, jnana_db::Outcome::Rows(r) if r.cell(0, 0) == Some("1")), "{engine:?}: {seen:?}");
    dropped(&o1, &table).await;
    within(30, "close", conn.close()).await;
    within(30, "close", other.close()).await;
}

async fn a_session_with_nothing_open_is_given_up(engine: Engine) {
    let (ice, p, _) = silent_relay(engine).await;
    let conn = open(p).await;
    let s1 = held(&conn).await;
    ice.freeze();
    tokio::time::sleep(Duration::from_secs(16)).await;
    assert_eq!(s1.snapshot().link, jnana_db::Link::Lost, "{engine:?}");
    ice.thaw();
    let ping = if engine == Engine::Oracle { "SELECT 1 FROM dual" } else { "SELECT 1" };
    // The first run finds it lost and reconnects; the next one runs.
    let (handle, done) = s1.start_script(ping, 10, RunRequest::default());
    let _ = within(60, "reconnect", done).await;
    drop(handle);
    let r = ran(&s1, ping).await;
    assert!(matches!(r[0].outcome, jnana_db::Outcome::Rows(_)), "{engine:?}: {r:?}");
    within(30, "close", conn.close()).await;
}

async fn stop_and_disconnect_end_the_wait(engine: Engine) {
    let (ice, p, direct) = silent_relay(engine).await;
    let conn = open(p).await;
    let (s1, table) = with_a_change(&conn).await;
    ice.freeze();
    tokio::time::sleep(Duration::from_secs(5)).await;
    let (handle, done) = s1.start_script(&format!("INSERT INTO {table} VALUES (2)"), 0, RunRequest::default());
    tokio::time::sleep(Duration::from_secs(1)).await;
    let words = s1.server_silent().expect("said to whoever waits");
    assert_eq!(&*words, "The server isn’t answering. This will run when it does.");
    within(5, "Stop", handle.cancel()).await.expect("stopped");
    let _ = within(5, "the run ends", done).await;
    drop(handle);
    assert!(s1.snapshot().txn.is_some(), "{engine:?}: Stop kept the change");
    within(30, "Disconnect", conn.close()).await;
    ice.thaw();
    let other = open(direct).await;
    let o1 = other.sessions().remove(0);
    let seen = ran(&o1, &format!("SELECT COUNT(*) FROM {table}")).await;
    assert!(matches!(&seen[0].outcome, jnana_db::Outcome::Rows(r) if r.cell(0, 0) == Some("0")), "{engine:?}: nothing was sent: {seen:?}");
    dropped(&o1, &table).await;
    within(30, "close", other.close()).await;
}

#[test]
fn a_silent_server_never_costs_an_open_change_postgres() {
    run(a_change_outlives_25_s_of_silence(Engine::Postgres));
}

#[test]
fn a_silent_server_never_costs_an_open_change_mysql() {
    run(a_change_outlives_25_s_of_silence(Engine::MySql));
}

#[test]
fn a_silent_server_never_costs_an_open_change_oracle() {
    run(a_change_outlives_25_s_of_silence(Engine::Oracle));
}

#[test]
fn a_silent_session_with_nothing_open_is_given_up() {
    run(async {
        for engine in Engine::ALL {
            a_session_with_nothing_open_is_given_up(engine).await;
        }
    });
}

#[test]
fn stop_and_disconnect_end_a_wait_on_a_silent_server() {
    run(async {
        for engine in Engine::ALL {
            stop_and_disconnect_end_the_wait(engine).await;
        }
    });
}

/// A Run waiting behind the ping doesn't count as something in flight: a
/// session with nothing open is still given up, and reconnected.
async fn a_run_pressed_in_the_silence_reconnects(engine: Engine) {
    let (ice, p, _) = silent_relay(engine).await;
    let conn = open(p).await;
    let s1 = held(&conn).await;
    ice.freeze();
    tokio::time::sleep(Duration::from_secs(4)).await;
    let ping = if engine == Engine::Oracle { "SELECT 1 FROM dual" } else { "SELECT 1" };
    let (handle, done) = s1.start_script(ping, 10, RunRequest::default());
    tokio::time::sleep(Duration::from_secs(12)).await;
    ice.thaw();
    let ran_it = within(60, "the run ends", done).await.expect("the run ran");
    drop(handle);
    let Gated::Ran(results) = ran_it else { panic!("{ran_it:?}") };
    assert!(matches!(results[0].outcome, jnana_db::Outcome::Error(_)), "{engine:?}: not sent: {results:?}");
    let r = ran(&s1, ping).await;
    assert!(matches!(r[0].outcome, jnana_db::Outcome::Rows(_)), "{engine:?}: {r:?}");
    within(30, "close", conn.close()).await;
}

/// The person's Reconnect, and then Disconnect, with a Commit waiting for a
/// silent server: the Commit is never sent, also once the server answers.
async fn a_waiting_commit_is_never_sent(engine: Engine, reconnect: bool) {
    let (ice, p, direct) = silent_relay(engine).await;
    let log = ActivityLog::default();
    let conn = within(30, "connect", Connection::open(p, log.clone())).await.expect("connects");
    let (s1, table) = with_a_change(&conn).await;
    let txn = s1.snapshot().txn.expect("open").id;
    // What Activity holds from here on is this Commit's.
    let before = log.last_seq();
    ice.freeze();
    tokio::time::sleep(Duration::from_secs(5)).await;
    let session = s1.clone();
    let commit = tokio::spawn(async move { session.commit(txn).await });
    tokio::time::sleep(Duration::from_secs(1)).await;
    assert!(!commit.is_finished(), "{engine:?}: it waits");
    if reconnect {
        let seen = conn.silent_sessions();
        assert!(!seen.is_empty());
        let on = conn.clone();
        let again = tokio::spawn(async move { on.reconnect_giving_up(&seen).await });
        tokio::time::sleep(Duration::from_secs(1)).await;
        ice.thaw();
        within(60, "Reconnect", again).await.expect("the task").expect("reconnects");
        assert!(s1.snapshot().txn.is_none(), "{engine:?}: given up");
    } else {
        within(30, "Disconnect", conn.close()).await;
        ice.thaw();
    }
    let told = within(30, "the Commit ends", commit).await.expect("the task");
    assert!(matches!(&told, Err(TxnError::Failed(m)) if m.starts_with("Not sent")), "{engine:?}: {told:?}");
    // Activity says it never went.
    let listed: Vec<_> = log.since(before).into_iter().filter(|e| e.sql.trim().eq_ignore_ascii_case("COMMIT")).collect();
    assert!(
        !listed.is_empty() && listed.iter().all(|e| matches!(&e.status, Err(why) if why.starts_with("Not sent"))),
        "{engine:?}: {listed:?}"
    );
    tokio::time::sleep(Duration::from_secs(2)).await;
    let other = open(direct).await;
    let o1 = other.sessions().remove(0);
    let seen = ran(&o1, &format!("SELECT COUNT(*) FROM {table}")).await;
    assert!(matches!(&seen[0].outcome, jnana_db::Outcome::Rows(r) if r.cell(0, 0) == Some("0")), "{engine:?}: {seen:?}");
    dropped(&o1, &table).await;
    within(30, "close", other.close()).await;
    if reconnect {
        within(30, "close", conn.close()).await;
    }
}

/// Reconnect gives up only what the person was asked about: a session whose
/// change they weren't shown is left waiting, and commits once answered.
async fn a_session_not_asked_about_is_left_alone(engine: Engine) {
    let (ice, p, direct) = silent_relay(engine).await;
    let conn = open(p).await;
    let (s1, table) = with_a_change(&conn).await;
    let lease = within(30, "a second connection", conn.acquire(jnana_db::Borrower(7))).await.expect("acquired");
    let s2: Arc<jnana_db::UserSession> = (*lease).clone();
    assert!(!Arc::ptr_eq(&s1, &s2));
    ran(&s2, &format!("INSERT INTO {table} VALUES (2)")).await;
    let second = s2.snapshot().txn.expect("open").id;
    ice.freeze();
    tokio::time::sleep(Duration::from_secs(5)).await;
    // As the person saw it: the first alone, as before the second went
    // silent.
    let seen: Vec<_> = conn.silent_sessions().into_iter().filter(|s| s.session == jnana_db::SessionId::FIRST).collect();
    assert_eq!(seen.len(), 1);
    let on = conn.clone();
    let again = tokio::spawn(async move { on.reconnect_giving_up(&seen).await });
    tokio::time::sleep(Duration::from_secs(1)).await;
    ice.thaw();
    within(60, "Reconnect", again).await.expect("the task").expect("reconnects");
    assert!(s1.snapshot().txn.is_none(), "{engine:?}: given up");
    assert_eq!(s2.snapshot().link, jnana_db::Link::Connected, "{engine:?}");
    assert_eq!(s2.snapshot().txn.map(|t| t.id), Some(second), "{engine:?}: left alone");
    tokio::time::sleep(Duration::from_secs(2)).await;
    within(30, "commit", s2.commit(second)).await.expect("commits");
    let other = open(direct).await;
    let o1 = other.sessions().remove(0);
    let counted = ran(&o1, &format!("SELECT COUNT(*) FROM {table}")).await;
    assert!(matches!(&counted[0].outcome, jnana_db::Outcome::Rows(r) if r.cell(0, 0) == Some("1")), "{engine:?}: {counted:?}");
    dropped(&o1, &table).await;
    drop(lease);
    within(30, "close", other.close()).await;
    within(30, "close", conn.close()).await;
}

#[test]
fn reconnect_leaves_a_session_it_did_not_ask_about() {
    run(async {
        for engine in Engine::ALL {
            a_session_not_asked_about_is_left_alone(engine).await;
        }
    });
}

/// MySQL says nothing of the transaction with an error, and is asked: a
/// server silent by then proves nothing, and the change stays.
#[test]
fn a_failed_statement_then_silence_keeps_the_change_on_mysql() {
    run(async {
        let (ice, p, direct) = silent_relay(Engine::MySql).await;
        let conn = open(p).await;
        let s1 = held(&conn).await;
        ran(&s1, "DROP TABLE jnana_tt_dup").await;
        ran(&s1, "CREATE TABLE jnana_tt_dup (id int PRIMARY KEY)").await;
        ran(&s1, "INSERT INTO jnana_tt_dup VALUES (1)").await;
        let txn = s1.snapshot().txn.expect("open").id;
        // Silent from right after the duplicate key's answer.
        *ice.after.lock() = Some("Duplicate entry");
        let (handle, done) = s1.start_script("INSERT INTO jnana_tt_dup VALUES (1)", 0, RunRequest::default());
        tokio::time::sleep(Duration::from_secs(22)).await;
        ice.thaw();
        let _ = within(30, "the run ends", done).await;
        drop(handle);
        assert_eq!(s1.snapshot().txn.map(|t| t.id), Some(txn), "the change is still open");
        tokio::time::sleep(Duration::from_secs(2)).await;
        within(30, "commit", s1.commit(txn)).await.expect("commits");
        let other = open(direct).await;
        let o1 = other.sessions().remove(0);
        let counted = ran(&o1, "SELECT COUNT(*) FROM jnana_tt_dup").await;
        assert!(matches!(&counted[0].outcome, jnana_db::Outcome::Rows(r) if r.cell(0, 0) == Some("1")), "{counted:?}");
        ran(&o1, "DROP TABLE jnana_tt_dup").await;
        within(30, "close", other.close()).await;
        within(30, "close", conn.close()).await;
    });
}

/// An agent's reconnect of a session that is only silent, and of one that
/// has answered since: neither is replaced, and the change commits.
#[test]
fn an_agents_reconnect_never_replaces_a_session_that_answers() {
    run(async {
        for engine in Engine::ALL {
            let (ice, p, direct) = silent_relay(engine).await;
            let conn = open(p).await;
            let (s1, table) = with_a_change(&conn).await;
            let txn = s1.snapshot().txn.expect("open").id;
            ice.freeze();
            tokio::time::sleep(Duration::from_secs(5)).await;
            within(10, "while silent", s1.reconnect_if_lost()).await.expect("left");
            ice.thaw();
            tokio::time::sleep(Duration::from_secs(2)).await;
            within(10, "once answered", s1.reconnect_if_lost()).await.expect("left");
            // Nor does a reconnect that was asked nothing: it says why.
            let refused = within(10, "reconnect", s1.reconnect_staged(|_, _| {})).await;
            assert_eq!(refused.expect_err("refused").kind, ConnectErrorKind::ChangeOpen, "{engine:?}");
            assert_eq!(s1.snapshot().txn.map(|t| t.id), Some(txn), "{engine:?}");
            within(30, "commit", s1.commit(txn)).await.expect("commits");
            let other = open(direct).await;
            let o1 = other.sessions().remove(0);
            let counted = ran(&o1, &format!("SELECT COUNT(*) FROM {table}")).await;
            assert!(matches!(&counted[0].outcome, jnana_db::Outcome::Rows(r) if r.cell(0, 0) == Some("1")), "{engine:?}: {counted:?}");
            dropped(&o1, &table).await;
            within(30, "close", other.close()).await;
            within(30, "close", conn.close()).await;
        }
    });
}

/// MySQL: a statement that commits by itself fails, then silence: nothing is
/// claimed, and the server is asked again once it answers.
#[test]
fn a_failed_alter_then_silence_is_settled_once_the_server_answers_on_mysql() {
    run(async {
        let (ice, p, _) = silent_relay(Engine::MySql).await;
        let conn = open(p).await;
        let s1 = held(&conn).await;
        ran(&s1, "DROP TABLE jnana_tt_dup").await;
        ran(&s1, "CREATE TABLE jnana_tt_dup (id int PRIMARY KEY)").await;
        ran(&s1, "INSERT INTO jnana_tt_dup VALUES (1)").await;
        assert!(s1.snapshot().txn.is_some());
        *ice.after.lock() = Some("Duplicate column");
        let alter = "ALTER TABLE jnana_tt_dup ADD id int";
        let (_asked, asks) = s1.start_script(alter, 0, RunRequest::default());
        let Gated::NeedsConfirmation(c) = asks.await.expect("the run ran") else { panic!("asks first") };
        let (handle, done) = s1.start_script(alter, 0, RunRequest::with_token(Some(c.token)));
        tokio::time::sleep(Duration::from_secs(12)).await;
        let ran_it = within(30, "the run ends", done).await.expect("the run ran");
        drop(handle);
        let Gated::Ran(results) = ran_it else { panic!("{ran_it:?}") };
        assert!(matches!(&results[0].outcome, jnana_db::Outcome::Error(e) if e.contains("Your earlier changes may still be open here")), "{results:?}");
        assert!(s1.snapshot().txn.is_some(), "still open here");
        ice.thaw();
        within(30, "asked again", async {
            while s1.snapshot().txn.is_some() {
                tokio::time::sleep(Duration::from_millis(100)).await;
            }
        })
        .await;
        ran(&s1, "DROP TABLE jnana_tt_dup").await;
        within(30, "close", conn.close()).await;
    });
}

/// A statement already on a server that stops answering, with a change open:
/// the first Stop says what stopping costs and closes nothing; the second
/// gives the statement up, and says the changes are gone.
#[test]
fn the_first_stop_of_a_sent_statement_keeps_the_change() {
    run(async {
        let (ice, mut p, _) = silent_relay(Engine::Postgres).await;
        p.keep_alive = None;
        let conn = open(p).await;
        let (s1, _) = with_a_change(&conn).await;
        // Silent from the moment the statement arrives.
        *ice.on.lock() = Some("pg_sleep");
        let (handle, done) = s1.start_script("SELECT pg_sleep(3)", 0, RunRequest::default());
        tokio::time::sleep(Duration::from_secs(1)).await;
        let first = within(10, "Stop", handle.cancel()).await;
        assert!(
            matches!(&first, Err(jnana_db::CancelError::Unreached { costs: jnana_db::Closing::Undoes })),
            "{first:?}"
        );
        tokio::time::sleep(Duration::from_secs(4)).await;
        assert!(s1.snapshot().txn.is_some() && s1.snapshot().link == jnana_db::Link::Connected, "nothing closed");
        let _ = within(10, "Stop again", handle.cancel()).await;
        let ran_it = within(10, "the run ends", done).await.expect("the run ran");
        drop(handle);
        let Gated::Ran(results) = ran_it else { panic!("{ran_it:?}") };
        let said = format!("{:?}", results[0].outcome);
        assert!(said.contains("Uncommitted changes are gone."), "{said}");
        ice.thaw();
        within(30, "close", conn.close()).await;
    });
}

/// The session of `with_a_change` running a statement nothing answers.
async fn stuck_with_a_change() -> (Arc<Ice>, Arc<Connection>, Arc<jnana_db::UserSession>, jnana_db::RunHandle, impl std::future::Future) {
    let (ice, mut p, _) = silent_relay(Engine::Postgres).await;
    p.keep_alive = None;
    let conn = open(p).await;
    let (s1, _) = with_a_change(&conn).await;
    *ice.on.lock() = Some("pg_sleep");
    let (handle, done) = s1.start_script("SELECT pg_sleep(3)", 0, RunRequest::default());
    tokio::time::sleep(Duration::from_secs(1)).await;
    (ice, conn, s1, handle, done)
}

fn change_is_open(s1: &jnana_db::UserSession) -> bool {
    s1.snapshot().txn.is_some() && s1.snapshot().link == jnana_db::Link::Connected
}

/// Once the person has been told what a second Stop costs, an agent's Stop
/// still closes nothing.
#[test]
fn an_agents_stop_after_the_persons_first_keeps_the_change() {
    run(async {
        let (ice, conn, s1, handle, _done) = stuck_with_a_change().await;
        let first = within(10, "the person's Stop", handle.cancel_by(jnana_db::CancelledBy::User)).await;
        assert!(matches!(&first, Err(jnana_db::CancelError::Unreached { .. })), "{first:?}");
        tokio::time::sleep(Duration::from_secs(2)).await;
        for _ in 0..2 {
            let agents = within(10, "the agent's Stop", handle.cancel_by(jnana_db::CancelledBy::Agent("a".into()))).await;
            assert!(matches!(&agents, Err(jnana_db::CancelError::PersonOnly(_))), "{agents:?}");
            assert!(change_is_open(&s1), "nothing closed");
        }
        ice.thaw();
        drop(handle);
        within(30, "close", conn.close()).await;
    });
}

/// A slow server is no silent one: presses that queue behind each other on
/// the control session neither close the connection nor offer to.
#[test]
fn further_stops_on_a_slow_server_close_nothing() {
    run(async {
        for change in [false, true] {
            let (ice, mut p, _) = silent_relay(Engine::Postgres).await;
            p.keep_alive = None;
            let conn = open(p).await;
            let s1 = if change { with_a_change(&conn).await.0 } else { held(&conn).await };
            ice.slow.store(true, Ordering::SeqCst);
            let (handle, done) = s1.start_script("SELECT pg_sleep(60)", 0, RunRequest::default());
            tokio::time::sleep(Duration::from_secs(1)).await;
            let mut presses = Vec::new();
            let pressing = async {
                tokio::pin!(done);
                loop {
                    let canceller = handle.canceller();
                    presses.push(tokio::spawn(async move { canceller.cancel_by(jnana_db::CancelledBy::User).await }));
                    tokio::select! {
                        _ = &mut done => break,
                        () = tokio::time::sleep(Duration::from_millis(500)) => {}
                    }
                }
            };
            within(40, "the run ends", pressing).await;
            for press in presses {
                let answered = within(15, "a press", press).await.expect("the task");
                assert!(
                    !matches!(answered, Err(jnana_db::CancelError::Unreached { .. } | jnana_db::CancelError::Refused { .. })),
                    "change {change}: {answered:?}"
                );
            }
            assert_eq!(s1.snapshot().link, jnana_db::Link::Connected, "change {change}");
            assert_eq!(s1.snapshot().txn.is_some(), change, "the change is as it was");
            ice.slow.store(false, Ordering::SeqCst);
            drop(handle);
            within(40, "close", conn.close()).await;
        }
    });
}

/// The server took the cancel, and the statement's own line is dead: past the
/// bound the person is told what closing costs, and the Stop after closes.
/// An agent's never does.
#[test]
fn a_cancel_taken_long_ago_with_no_answer_has_a_way_out() {
    run(async {
        let (ice, mut p, _) = silent_relay(Engine::Postgres).await;
        p.keep_alive = None;
        let conn = open(p).await;
        let (s1, _) = with_a_change(&conn).await;
        ice.mute.store(true, Ordering::SeqCst);
        limits::BREAK_ANSWER.set(Duration::from_secs(3));
        let (handle, done) = s1.start_script("SELECT pg_sleep(60)", 0, RunRequest::default());
        tokio::time::sleep(Duration::from_secs(1)).await;
        let stop = || handle.cancel_by(jnana_db::CancelledBy::User);
        within(10, "Stop", stop()).await.expect("the server takes it");
        // Not before the bound.
        tokio::time::sleep(Duration::from_secs(1)).await;
        within(10, "an early Stop", stop()).await.expect("sent again");
        assert!(change_is_open(&s1));
        tokio::time::sleep(Duration::from_secs(3)).await;
        // A held key: its first press is told, its repeats do nothing.
        jnana_db::stop_key_down("Esc");
        let told = within(10, "a late Stop", stop()).await;
        assert!(
            matches!(&told, Err(jnana_db::CancelError::Unanswered { costs: jnana_db::Closing::Undoes })),
            "{told:?}"
        );
        assert!(told.unwrap_err().naming("Esc").contains("may still be rolling back"));
        for _ in 0..4 {
            tokio::time::sleep(Duration::from_millis(600)).await;
            jnana_db::stop_key_down("Esc");
            let _ = within(10, "a repeat", stop()).await;
        }
        jnana_db::stop_key_up("Esc");
        let agents = within(10, "an agent's", handle.cancel_by(jnana_db::CancelledBy::Agent("a".into()))).await;
        assert!(agents.is_err(), "{agents:?}");
        assert!(change_is_open(&s1), "nothing closed yet");
        within(10, "the press that closes", stop()).await.expect("closes");
        within(10, "the run ends", done).await.expect("ran");
        assert!(!change_is_open(&s1));
        limits::BREAK_ANSWER.set(Duration::from_secs(30));
        ice.mute.store(false, Ordering::SeqCst);
        drop(handle);
        within(30, "close", conn.close()).await;
    });
}

/// A block that swallows the first cancels, the automatic ones too: the Stop
/// past the bound is told what closing costs and sends one more, which ends
/// it with the connection and the change kept.
#[test]
fn a_late_stop_sends_the_cancel_with_its_words() {
    run(async {
        let (_ice, mut p, _) = silent_relay(Engine::Postgres).await;
        p.keep_alive = None;
        let conn = open(p).await;
        let (s1, _) = with_a_change(&conn).await;
        limits::BREAK_ANSWER.set(Duration::from_secs(8));
        // One handler for the first cancel and each of the five resends.
        let block = "DO $$ BEGIN FOR i IN 1..7 LOOP \
                     BEGIN PERFORM pg_sleep(60); EXCEPTION WHEN query_canceled THEN NULL; END; \
                     END LOOP; END $$";
        let (handle, done) = s1.start_script(block, 0, RunRequest::default());
        tokio::time::sleep(Duration::from_secs(1)).await;
        let stop = || handle.cancel_by(jnana_db::CancelledBy::User);
        within(10, "Stop", stop()).await.expect("the server takes it");
        tokio::time::sleep(Duration::from_secs(9)).await;
        let told = within(10, "a late Stop", stop()).await;
        assert!(matches!(&told, Err(jnana_db::CancelError::Unanswered { .. })), "{told:?}");
        within(10, "the block ends", done).await.expect("ran");
        assert!(change_is_open(&s1), "nothing closed");
        limits::BREAK_ANSWER.set(Duration::from_secs(30));
        drop(handle);
        within(30, "close", conn.close()).await;
    });
}

/// A held key's first repeat comes later than a double click would: it is
/// still no further Stop, so one cancel goes out for the whole hold.
#[test]
fn a_held_escape_sends_one_cancel() {
    run(async {
        let (ice, mut p, _) = silent_relay(Engine::Postgres).await;
        p.keep_alive = None;
        let log = ActivityLog::default();
        let conn = within(30, "connect", Connection::open(p, log.clone())).await.expect("connects");
        let (s1, _) = with_a_change(&conn).await;
        ice.mute.store(true, Ordering::SeqCst);
        let (handle, _done) = s1.start_script("SELECT pg_sleep(60)", 0, RunRequest::default());
        tokio::time::sleep(Duration::from_secs(1)).await;
        for _ in 0..5 {
            jnana_db::stop_key_down("Esc");
            let _ = within(10, "Esc", handle.cancel_by(jnana_db::CancelledBy::User)).await;
            tokio::time::sleep(Duration::from_millis(600)).await;
        }
        jnana_db::stop_key_up("Esc");
        tokio::time::sleep(Duration::from_secs(2)).await;
        let sent = log.since(0).iter().filter(|e| e.statement_line().contains("pg_cancel_backend")).count();
        assert_eq!(sent, 1, "the key was pressed once");
        ice.mute.store(false, Ordering::SeqCst);
        drop(handle);
        within(30, "close", conn.close()).await;
    });
}

/// Once told what closing costs, the confirming press closes at once: it
/// doesn't wait for a control session to open to a server that says nothing.
#[test]
fn the_confirming_press_closes_without_waiting_for_a_control_session() {
    run(async {
        let (ice, conn, s1, handle, done) = stuck_with_a_change().await;
        let first = within(10, "Stop", handle.cancel_by(jnana_db::CancelledBy::User)).await;
        assert!(matches!(&first, Err(jnana_db::CancelError::Unreached { .. })), "{first:?}");
        // The control session has been found dead by now.
        tokio::time::sleep(Duration::from_secs(3)).await;
        let pressed = Instant::now();
        within(10, "the second Stop", handle.cancel_by(jnana_db::CancelledBy::User)).await.expect("closes");
        let _ = within(10, "the run ends", done).await;
        assert!(pressed.elapsed() < Duration::from_secs(4), "{:?}", pressed.elapsed());
        assert!(!change_is_open(&s1));
        ice.thaw();
        drop(handle);
        within(30, "close", conn.close()).await;
    });
}

/// What was told about closing stands only so long: a press after that is a
/// first one again, and closing wants the words anew.
#[test]
fn a_press_long_after_the_words_is_a_first_press_again() {
    run(async {
        let (ice, conn, s1, handle, done) = stuck_with_a_change().await;
        limits::TOLD_STANDS.set(Duration::from_secs(3));
        let stop = || handle.cancel_by(jnana_db::CancelledBy::User);
        let unreached = |r: &Result<(), jnana_db::CancelError>| matches!(r, Err(jnana_db::CancelError::Unreached { .. }));
        let first = within(10, "Stop", stop()).await;
        assert!(unreached(&first), "{first:?}");
        tokio::time::sleep(Duration::from_secs(4)).await;
        let again = within(15, "a Stop long after", stop()).await;
        assert!(unreached(&again), "told anew: {again:?}");
        assert!(change_is_open(&s1), "nothing closed");
        tokio::time::sleep(Duration::from_millis(1200)).await;
        within(10, "the Stop after the words", stop()).await.expect("closes");
        let _ = within(10, "the run ends", done).await;
        assert!(!change_is_open(&s1));
        limits::TOLD_STANDS.set(Duration::from_secs(30));
        ice.thaw();
        drop(handle);
        within(30, "close", conn.close()).await;
    });
}

/// A server silent once, the session closed and reconnected: the control
/// session is back before the next silence, so that one's first Stop says its
/// words as soon as on a fresh connection.
#[test]
fn a_reconnect_opens_the_control_session_again() {
    run(async {
        for (engine, sleep, word) in [(Engine::Postgres, "SELECT pg_sleep(60)", "pg_sleep"), (Engine::MySql, "SELECT SLEEP(60)", "SLEEP")] {
            let (ice, p, _) = silent_relay(engine).await;
            let conn = open(p).await;
            let (s1, table) = with_a_change(&conn).await;
            // Silent: told, then closed; the control session dies meanwhile.
            *ice.on.lock() = Some(word);
            let (handle, done) = s1.start_script(sleep, 0, RunRequest::default());
            tokio::time::sleep(Duration::from_secs(1)).await;
            let _ = within(10, "Stop", handle.cancel_by(jnana_db::CancelledBy::User)).await;
            tokio::time::sleep(Duration::from_secs(5)).await;
            within(10, "the second Stop", handle.cancel_by(jnana_db::CancelledBy::User)).await.expect("closes");
            let _ = within(10, "the run ends", done).await;
            drop(handle);
            // The server is back.
            ice.thaw();
            within(30, "reconnect", s1.reconnect_staged(|_, _| {})).await.expect("reconnects");
            ran(&s1, &format!("INSERT INTO {table} VALUES (2)")).await;
            assert!(s1.snapshot().txn.is_some(), "{engine:?}: a change is open again");
            tokio::time::sleep(Duration::from_secs(1)).await;
            // Silent again.
            *ice.on.lock() = Some(word);
            let (handle, _done) = s1.start_script(sleep, 0, RunRequest::default());
            tokio::time::sleep(Duration::from_secs(1)).await;
            let pressed = Instant::now();
            let told = within(15, "Stop", handle.cancel_by(jnana_db::CancelledBy::User)).await;
            assert!(matches!(&told, Err(jnana_db::CancelError::Unreached { .. })), "{engine:?}: {told:?}");
            assert!(pressed.elapsed() < Duration::from_millis(4500), "{engine:?}: {:?}", pressed.elapsed());
            ice.thaw();
            drop(handle);
            within(30, "close", conn.close()).await;
        }
    });
}

/// A silence long enough that the reconnect fails: however the session comes
/// back after it (a statement on it, or a new one from the pool in its place),
/// the control session is back before the next silence.
#[test]
fn a_session_back_after_a_failed_reconnect_brings_the_control_session_with_it() {
    run(async {
        for (engine, sleep, word) in [(Engine::Postgres, "SELECT pg_sleep(60)", "pg_sleep"), (Engine::MySql, "SELECT SLEEP(60)", "SLEEP")] {
            for from_pool in [false, true] {
                let (ice, p, direct) = silent_relay(engine).await;
                let conn = open(p).await;
                // The tab's lease, as the app holds it: let go, a lost session is closed.
                let lease = conn.acquire(jnana_db::Borrower(1)).await.expect("the tab's session");
                let mut s1 = (*lease).clone();
                let table = format!("jnana_tt_back_{from_pool}_{}", std::process::id());
                a_change_in(&s1, &table).await;
                limits::RECONNECT.set(Duration::from_secs(4));
                *ice.on.lock() = Some(word);
                let (handle, done) = s1.start_script(sleep, 0, RunRequest::default());
                tokio::time::sleep(Duration::from_secs(1)).await;
                let _ = within(10, "Stop", handle.cancel_by(jnana_db::CancelledBy::User)).await;
                tokio::time::sleep(Duration::from_secs(5)).await;
                within(10, "the second Stop", handle.cancel_by(jnana_db::CancelledBy::User)).await.expect("closes");
                let _ = within(10, "the run ends", done).await;
                drop(handle);
                // Still silent: Jnana's own reconnect fails.
                tokio::time::sleep(Duration::from_secs(10)).await;
                limits::RECONNECT.set(Duration::ZERO);
                assert_ne!(s1.snapshot().link, jnana_db::Link::Connected, "{engine:?}: still lost");
                ice.thaw();
                let lease = if from_pool {
                    drop(lease);
                    tokio::time::sleep(Duration::from_millis(500)).await;
                    let lease = conn.acquire(jnana_db::Borrower(1)).await.expect("a session in its place");
                    s1 = (*lease).clone();
                    assert_eq!(s1.snapshot().link, jnana_db::Link::Connected, "{engine:?}");
                    lease
                } else {
                    // Brings the session back and is not run.
                    let (handle, done) = s1.start_script("SELECT 1", 0, RunRequest::default());
                    let _ = within(30, "the statement that reconnects", done).await;
                    drop(handle);
                    lease
                };
                ran(&s1, &format!("INSERT INTO {table} VALUES (2)")).await;
                assert!(s1.snapshot().txn.is_some(), "{engine:?}: a change is open again");
                tokio::time::sleep(Duration::from_secs(1)).await;
                // Silent again.
                *ice.on.lock() = Some(word);
                let (handle, _done) = s1.start_script(sleep, 0, RunRequest::default());
                tokio::time::sleep(Duration::from_secs(1)).await;
                let pressed = Instant::now();
                let told = within(15, "Stop", handle.cancel_by(jnana_db::CancelledBy::User)).await;
                assert!(matches!(&told, Err(jnana_db::CancelError::Unreached { .. })), "{engine:?}, {from_pool}: {told:?}");
                assert!(pressed.elapsed() < Duration::from_millis(4500), "{engine:?}, {from_pool}: {:?}", pressed.elapsed());
                ice.thaw();
                drop(handle);
                drop(lease);
                within(30, "close", conn.close()).await;
                let other = open(direct).await;
                dropped(&other.sessions().remove(0), &table).await;
                within(30, "close", other.close()).await;
            }
        }
    });
}

/// A Disconnect right after a reconnect, before the control session is opened
/// again or while it signs in: nothing of Jnana's stays on the server, and a
/// connection opened again can Stop.
#[test]
fn a_disconnect_right_after_a_reconnect_leaves_no_control_session() {
    run(async {
        for (engine, sleep) in [(Engine::Postgres, "SELECT pg_sleep(60)"), (Engine::MySql, "SELECT SLEEP(60)")] {
            // At once; while the opening waits its round; while it signs in.
            for after in [0, 100, 260] {
                let (ice, p, _) = silent_relay(engine).await;
                let conn = open(p.clone()).await;
                let s1 = held(&conn).await;
                // Silent long enough for the control session's ping to give it
                // up: there is one to open again after the reconnect.
                let before = ice.lines.load(Ordering::SeqCst);
                ice.freeze();
                tokio::time::sleep(Duration::from_secs(9)).await;
                ice.thaw();
                tokio::time::sleep(Duration::from_secs(1)).await;
                assert!(ice.lines.load(Ordering::SeqCst) < before, "{engine:?}: a session was given up");
                within(30, "reconnect", s1.reconnect_staged(|_, _| {})).await.expect("reconnects");
                tokio::time::sleep(Duration::from_millis(after)).await;
                within(30, "disconnect", conn.close()).await;
                tokio::time::sleep(Duration::from_secs(3)).await;
                assert_eq!(ice.lines.load(Ordering::SeqCst), 0, "{engine:?}, {after} ms: a connection is left");

                let conn = open(p).await;
                let s1 = held(&conn).await;
                let (handle, done) = s1.start_script(sleep, 0, RunRequest::default());
                tokio::time::sleep(Duration::from_secs(1)).await;
                within(15, "Stop", handle.cancel_by(jnana_db::CancelledBy::User)).await.expect("taken");
                let _ = within(15, "the run ends", done).await;
                drop(handle);
                within(30, "close", conn.close()).await;
            }
        }
    });
}

/// A control session that had died unnoticed says nothing of the server: one
/// press opens another, and the statement is cancelled with the connection
/// kept.
#[test]
fn a_dead_control_session_is_opened_again_by_the_one_press() {
    run(async {
        for change in [false, true] {
            let (ice, mut p, _) = silent_relay(Engine::Postgres).await;
            p.keep_alive = None;
            let conn = open(p).await;
            let s1 = if change { with_a_change(&conn).await.0 } else { held(&conn).await };
            let (handle, done) = s1.start_script("SELECT pg_sleep(30)", 0, RunRequest::default());
            tokio::time::sleep(Duration::from_secs(1)).await;
            ice.cut_lane.store(true, Ordering::SeqCst);
            within(15, "Stop", handle.cancel_by(jnana_db::CancelledBy::User)).await.expect("taken");
            within(15, "the run ends", done).await.expect("ran");
            assert!(!ice.cut_lane.load(Ordering::SeqCst), "the control session was cut");
            assert_eq!(s1.snapshot().link, jnana_db::Link::Connected, "change {change}");
            assert_eq!(s1.snapshot().txn.is_some(), change, "the change is as it was");
            drop(handle);
            within(30, "close", conn.close()).await;
        }
    });
}

/// Esc held for 10 s presses Stop again and again, at any repeat rate: none
/// of the repeats is the second press. Let go and pressed once, it is.
#[test]
fn a_held_escape_never_presses_the_second_stop() {
    run(async {
        for every in [Duration::from_millis(500), Duration::from_millis(1500)] {
            let (ice, conn, s1, handle, done) = stuck_with_a_change().await;
            let mut presses = Vec::new();
            let started = Instant::now();
            while started.elapsed() < Duration::from_secs(10) {
                jnana_db::stop_key_down("Esc");
                let canceller = handle.canceller();
                presses.push(tokio::spawn(async move { canceller.cancel_by(jnana_db::CancelledBy::User).await }));
                tokio::time::sleep(every).await;
            }
            for p in presses {
                let _ = within(10, "a press", p).await.expect("the task");
            }
            assert!(change_is_open(&s1), "{every:?}: nothing closed");
            jnana_db::stop_key_up("Esc");
            tokio::time::sleep(Duration::from_millis(400)).await;
            jnana_db::stop_key_down("Esc");
            let _ = within(10, "Esc once more", handle.cancel_by(jnana_db::CancelledBy::User)).await;
            jnana_db::stop_key_up("Esc");
            let _ = within(10, "the run ends", done).await;
            assert!(!change_is_open(&s1), "{every:?}: the person's own press closes");
            ice.thaw();
            drop(handle);
            within(30, "close", conn.close()).await;
        }
    });
}

/// Esc pressed just after the words is refused, and holding on to it never
/// makes it count: its repeats, however slow, are of a key that went down
/// too soon.
#[test]
fn an_escape_pressed_too_soon_and_held_never_counts() {
    run(async {
        let (ice, conn, s1, handle, _done) = stuck_with_a_change().await;
        jnana_db::stop_key_down("Esc");
        let _ = within(10, "Stop", handle.cancel_by(jnana_db::CancelledBy::User)).await;
        jnana_db::stop_key_up("Esc");
        tokio::time::sleep(Duration::from_millis(200)).await;
        for every in [0, 500, 500, 500, 500, 500] {
            tokio::time::sleep(Duration::from_millis(every)).await;
            jnana_db::stop_key_down("Esc");
            let again = within(10, "a repeat", handle.cancel_by(jnana_db::CancelledBy::User)).await;
            assert!(matches!(&again, Err(jnana_db::CancelError::TooSoon { .. })), "{again:?}");
            assert!(change_is_open(&s1), "nothing closed");
        }
        jnana_db::stop_key_up("Esc");
        ice.thaw();
        drop(handle);
        within(30, "close", conn.close()).await;
    });
}

/// A key let go right after it pressed, before the press reaches the
/// database thread, was still held when it pressed.
#[test]
fn a_held_escape_let_go_right_after_a_repeat_closes_nothing() {
    run(async {
        let (ice, conn, s1, handle, _done) = stuck_with_a_change().await;
        jnana_db::stop_key_down("Esc");
        // Held as a keyboard holds it: a repeat every 300 ms, through the
        // first Stop's wait and after it.
        let held = tokio::spawn(async {
            loop {
                tokio::time::sleep(Duration::from_millis(300)).await;
                jnana_db::stop_key_down("Esc");
            }
        });
        let _ = within(10, "Stop", handle.cancel_by(jnana_db::CancelledBy::User)).await;
        tokio::time::sleep(Duration::from_millis(1500)).await;
        held.abort();
        jnana_db::stop_key_down("Esc");
        let press = jnana_db::StopPress::now();
        jnana_db::stop_key_up("Esc");
        let again = within(10, "the repeat", press.carried(handle.cancel_by(jnana_db::CancelledBy::User))).await;
        assert!(matches!(&again, Err(jnana_db::CancelError::TooSoon { .. })), "{again:?}");
        assert!(change_is_open(&s1), "nothing closed");
        ice.thaw();
        drop(handle);
        within(30, "close", conn.close()).await;
    });
}

/// A press too soon after the words does nothing and is told once.
#[test]
fn a_refused_press_says_how_to_press() {
    run(async {
        let (ice, conn, s1, handle, _done) = stuck_with_a_change().await;
        let _ = within(10, "Stop", handle.cancel_by(jnana_db::CancelledBy::User)).await;
        let second = within(10, "at once", handle.cancel_by(jnana_db::CancelledBy::User)).await;
        let Err(e @ jnana_db::CancelError::TooSoon { first: true, .. }) = &second else { panic!("{second:?}") };
        assert!(e.naming("Stop").ends_with("Wait a moment, then press Stop once more."), "{e}");
        let third = within(10, "again", handle.cancel_by(jnana_db::CancelledBy::User)).await;
        assert!(matches!(&third, Err(jnana_db::CancelError::TooSoon { first: false, .. })), "{third:?}");
        assert!(change_is_open(&s1), "nothing closed");
        ice.thaw();
        drop(handle);
        within(30, "close", conn.close()).await;
    });
}

/// A COMMIT whose wait is cut off isn't left shown as waiting to be sent.
#[test]
fn a_commit_cut_off_while_waiting_is_no_longer_waiting() {
    run(async {
        let (ice, p, _) = silent_relay(Engine::Postgres).await;
        let conn = open(p).await;
        let (s1, _) = with_a_change(&conn).await;
        let txn = s1.snapshot().txn.expect("open").id;
        ice.freeze();
        tokio::time::sleep(Duration::from_secs(5)).await;
        let session = s1.clone();
        let commit = tokio::spawn(async move { session.commit(txn).await });
        tokio::time::sleep(Duration::from_secs(1)).await;
        assert!(s1.commit_unsent(), "it waits");
        commit.abort();
        let _ = commit.await;
        assert!(!s1.commit_unsent());
        ice.thaw();
        within(30, "close", conn.close()).await;
    });
}

/// Closing while a reconnect is on its way says nothing of the reconnect.
#[test]
fn closing_during_a_reconnect_announces_no_failed_reconnect() {
    run(async {
        let (ice, p) = relay().await;
        let log = ActivityLog::default();
        let conn = within(30, "connect", Connection::open(p, log.clone())).await.expect("connects");
        let s1 = conn.sessions().remove(0);
        let before = log.last_seq();
        ice.freeze();
        let session = s1.clone();
        let again = tokio::spawn(async move { session.reconnect_staged(|_, _| {}).await });
        tokio::time::sleep(Duration::from_millis(500)).await;
        let closing = conn.clone();
        let closed = tokio::spawn(async move { closing.close().await });
        tokio::time::sleep(Duration::from_millis(500)).await;
        ice.thaw();
        let _ = within(60, "the reconnect", again).await.expect("the task");
        within(30, "close", closed).await.expect("the task");
        let said = format!("{:?}", log.since(before));
        assert!(!said.contains("didn’t finish"), "{said}");
    });
}

/// The person's next statement, sent once the server answers, opens a new
/// transaction: what was committed before isn't listed with it.
#[test]
fn committed_writes_are_not_listed_with_the_next_transaction_on_mysql() {
    run(async {
        let (ice, p, _) = silent_relay(Engine::MySql).await;
        let conn = open(p).await;
        let s1 = conn.sessions().remove(0);
        ran(&s1, "DROP TABLE jnana_tt_dup").await;
        ran(&s1, "CREATE TABLE jnana_tt_dup (id int PRIMARY KEY)").await;
        ran(&s1, "INSERT INTO jnana_tt_dup VALUES (1)").await;
        *ice.after.lock() = Some("Duplicate column");
        // It asks first, the insert being open.
        let alter = "ALTER TABLE jnana_tt_dup ADD id int";
        let (_asked, asks) = s1.start_script(alter, 0, RunRequest::default());
        let Gated::NeedsConfirmation(c) = within(30, "asked", asks).await.expect("the run ran") else { panic!("asks first") };
        let (handle, done) = s1.start_script(alter, 0, RunRequest::with_token(Some(c.token)));
        let _ = within(30, "the run ends", done).await;
        drop(handle);
        // Waits behind the unanswered ping, and goes first once it answers.
        let (handle, done) = s1.start_script("INSERT INTO jnana_tt_dup VALUES (2)", 0, RunRequest::default());
        tokio::time::sleep(Duration::from_secs(1)).await;
        ice.thaw();
        let _ = within(30, "the insert", done).await;
        drop(handle);
        let t = s1.snapshot().txn.expect("the insert waits for Commit");
        assert_eq!(t.writes.len(), 1, "{t:?}");
        within(30, "rollback", s1.rollback(t.id)).await.expect("rolls back");
        ran(&s1, "DROP TABLE jnana_tt_dup").await;
        within(30, "close", conn.close()).await;
    });
}

/// A crash inside a replacement leaves nothing held, and two reconnects at
/// once make one.
#[test]
fn a_reconnect_that_crashes_or_queues_leaves_a_usable_session() {
    run(async {
        let (_ice, p, _) = silent_relay(Engine::Postgres).await;
        let conn = open(p).await;
        let s1 = conn.sessions().remove(0);
        let crashed = within(30, "reconnect", s1.reconnect_staged(|_, _| panic!("a fault"))).await;
        assert!(crashed.is_err());
        assert_eq!(s1.snapshot().link, jnana_db::Link::Connected, "not left reconnecting");
        ran(&s1, "SELECT 1").await;
        let epoch = s1.snapshot().epoch;
        let (a, b) = within(30, "two reconnects", async {
            tokio::join!(s1.reconnect_staged(|_, _| {}), s1.reconnect_staged(|_, _| {}))
        })
        .await;
        a.expect("the first");
        b.expect("the second says no error");
        assert_eq!(s1.snapshot().epoch.get(), epoch.get() + 1, "one new session");
        within(30, "close", conn.close()).await;
    });
}

#[test]
fn a_run_pressed_in_a_silence_with_nothing_open_reconnects() {
    run(async {
        for engine in Engine::ALL {
            a_run_pressed_in_the_silence_reconnects(engine).await;
        }
    });
}

#[test]
fn reconnect_gives_up_a_silent_session_and_never_sends_its_waiting_commit() {
    run(async {
        for engine in Engine::ALL {
            a_waiting_commit_is_never_sent(engine, true).await;
        }
    });
}

#[test]
fn disconnect_never_sends_a_waiting_commit() {
    run(async {
        for engine in Engine::ALL {
            a_waiting_commit_is_never_sent(engine, false).await;
        }
    });
}

#[test]
fn slow_session_setup_sql_is_named() {
    run(async {
        let (_ice, mut p) = relay().await;
        p.session_sql = "SELECT pg_sleep(20)".into();
        limits::SETUP_SQL.set(Duration::from_secs(2));
        let connected = within(15, "connect", Connection::open(p, ActivityLog::default())).await;
        limits::SETUP_SQL.set(Duration::from_secs(30));
        let e = connected.err().expect("too slow");
        let e = ConnectError::from_anyhow(&e).expect("a connect error");
        assert!(e.hint.starts_with("Session setup SQL did not finish"), "{e}");
    });
}
