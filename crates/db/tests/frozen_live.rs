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

async fn pass(mut from: tokio::net::tcp::OwnedReadHalf, mut to: tokio::net::tcp::OwnedWriteHalf, ice: Arc<Ice>, client: bool) {
    let mut buf = vec![0u8; 16 * 1024];
    while let Ok(n) = from.read(&mut buf).await {
        if n == 0 {
            break;
        }
        let needle = *ice.on.lock();
        if client && needle.is_some_and(|w| buf[..n].windows(w.len()).any(|c| c == w.as_bytes())) {
            ice.freeze();
        }
        while ice.frozen.load(Ordering::SeqCst) {
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        if to.write_all(&buf[..n]).await.is_err() {
            break;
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
            tokio::spawn(pass(cr, sw, shared.clone(), true));
            tokio::spawn(pass(sr, cw, shared.clone(), false));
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
        let _ = within(10, "Stop", s1.stop()).await;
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
