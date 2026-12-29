//! Live timing of big terminal results on the local databases' lab data
//! (`dev/seed_lab_*.sql`), part of `console_live`. Run with
//! `JNANA_LIVE_TESTS=1`; prints a table (`--nocapture`) and fails only on
//! a step slower than its budget.
//!
//! What it times, through the same API the terminal tab uses
//! (`TerminalSession::start_console_typed`, History on with Keep results,
//! as the app sets it):
//! - connect and open the terminal session;
//! - each statement: the whole call (gate, send, fetch, decode, History),
//!   and the result's own `elapsed` (the send-to-last-row time a block shows);
//! - the console formatting of the result (what the terminal prints);
//! - one column at a time, so a slow decode shows up by its type.

use std::sync::Arc;
use std::time::{Duration, Instant};

use jnana_db::console::{Console, ConsoleDefaults, TerminalSession};
use jnana_db::{ActivityLog, Borrower, Connection, ConnectionProfile, Engine, Gated, Outcome, RunRequest, StatementResult};

fn enabled() -> bool {
    let on = std::env::var("JNANA_LIVE_TESTS").is_ok_and(|v| v == "1");
    if !on {
        eprintln!("skipped: set JNANA_LIVE_TESTS=1 to run live database tests");
    }
    on
}

fn profile(engine: Engine) -> ConnectionProfile {
    let mut p = ConnectionProfile::new(engine);
    p.name = format!("live timing {}", engine.label());
    match engine {
        Engine::Postgres => {
            p.user = "postgres".into();
            p.database = "shop".into();
        }
        Engine::MySql => {
            p.host = "127.0.0.1".into();
            p.user = "jnana".into();
            p.database = "lab".into();
        }
        Engine::Oracle => {
            p.user = "jnana".into();
            p.database = "FREEPDB1".into();
        }
    }
    p.password = "jnana".into();
    p
}

/// A step slower than this fails the test: the lab tables hold at most
/// 7,000 rows, which the drivers fetch in well under a second locally.
const BUDGET: Duration = Duration::from_secs(5);
const ROW_LIMIT: usize = 10_000;

fn block_on<F: std::future::Future>(f: F) -> F::Output {
    jnana_db::runtime().block_on(f)
}

async fn timed<T>(what: &str, f: impl std::future::Future<Output = T>) -> (T, Duration) {
    let started = Instant::now();
    let r = tokio::time::timeout(Duration::from_secs(60), f).await.unwrap_or_else(|_| panic!("{what}: no answer within 60 s"));
    (r, started.elapsed())
}

async fn run(t: &TerminalSession, sql: &str) -> (StatementResult, Duration) {
    let (g, wall) = timed(sql, async {
        let (h, d) = t.start_console_typed(sql, None, ROW_LIMIT, RunRequest::default());
        let g = d.await.expect("run");
        drop(h);
        g
    })
    .await;
    match g {
        Gated::Ran(r) => (r, wall),
        other => panic!("{sql}: {other:?}"),
    }
}

fn rows(r: &StatementResult) -> usize {
    match &r.outcome {
        Outcome::Rows(rs) => rs.row_count(),
        other => panic!("{}: {other:?}", r.sql),
    }
}

fn ms(d: Duration) -> String {
    format!("{:.1} ms", d.as_secs_f64() * 1000.0)
}

/// Times each table whole, then column by column; returns the slow steps.
async fn time_tables(engine: Engine, tables: &[&str], qualify: &str) -> Vec<String> {
    let mut slow = Vec::new();
    let dir = std::env::temp_dir().join(format!("jnana-live-timing-{}-{}", engine.label(), std::process::id()));
    let history = jnana_db::Store::at(&dir).open_history().expect("history");

    let (conn, connect) = timed("connect", Connection::open(profile(engine), ActivityLog::default())).await;
    let conn: Arc<Connection> = conn.expect("connect");
    conn.set_history(Some(history.clone()));
    let (t, open) = timed("open terminal", conn.open_terminal(Borrower(9101), &ConsoleDefaults::native(engine))).await;
    let t = t.expect("open terminal");
    let mut console = Console::new(engine);
    console.set_server_version(&t.server_info().version);
    eprintln!("\n== {} == connect {}, open terminal {}", engine.label(), ms(connect), ms(open));

    for table in tables {
        let sql = format!("select * from {qualify}{table}");
        let (r, wall) = run(&t, &sql).await;
        let n = rows(&r);
        let started = Instant::now();
        let text = console.format(&r, false);
        let format = started.elapsed();
        eprintln!(
            "{sql}: {n} rows, call {}, result elapsed {}, format {} ({} KB)",
            ms(wall),
            ms(r.elapsed),
            ms(format),
            text.len() / 1024
        );
        for (what, d) in [("call", wall), ("format", format)] {
            if d > BUDGET {
                slow.push(format!("{sql}: {what} {}", ms(d)));
            }
        }
        // Column by column: a slow decode shows by its type.
        let Outcome::Rows(rs) = &r.outcome else { unreachable!() };
        for c in &rs.columns {
            let sql = format!("select {} from {qualify}{table}", c.name);
            let (r, wall) = run(&t, &sql).await;
            eprintln!("    {:<18} {:<14} call {:>10}, elapsed {:>10}", c.name, c.type_name, ms(wall), ms(r.elapsed));
            if wall > BUDGET {
                slow.push(format!("{sql} ({}): {}", c.type_name, ms(wall)));
            }
        }
    }
    let (_, flush) = timed("history flush", async { history.flush() }).await;
    eprintln!("history flush {}", ms(flush));
    drop(t);
    conn.close().await;
    let _ = std::fs::remove_dir_all(&dir);
    slow
}

const LAB: [&str; 4] = ["cart_lines", "reviews", "catalog_items", "payments"];

#[test]
fn live_lab_results_fetch_in_time() {
    if !enabled() {
        return;
    }
    block_on(async {
        // Each only once its lab seed is applied (the grants in
        // dev/seed_lab_*_grant.sql are the user's to run).
        let mut slow = Vec::new();
        if lab_exists_postgres().await {
            slow.extend(time_tables(Engine::Postgres, &LAB, "lab.").await);
        } else {
            eprintln!("skipped PostgreSQL: timing needs the lab seed (dev/seed_lab_postgres.sql).");
        }
        if lab_exists_mysql().await {
            slow.extend(time_tables(Engine::MySql, &LAB, "").await);
        } else {
            eprintln!("skipped MariaDB and MySQL: timing needs the lab seed (dev/seed_lab_mysql_grant.sql, then dev/seed_lab_mysql.sql, or dev/seed_lab_mysql8.sql for MySQL).");
        }
        if lab_exists_oracle().await {
            slow.extend(time_tables(Engine::Oracle, &LAB, "lab.").await);
        } else {
            eprintln!("skipped Oracle: no LAB schema visible to jnana (dev/seed_lab_oracle_grant.sql, then dev/seed_lab_oracle.sql)");
        }
        assert!(slow.is_empty(), "slower than {BUDGET:?}:\n{}", slow.join("\n"));
    });
}

/// Whether `count` (one row, one value) finds all four lab tables.
async fn lab_has_tables(engine: Engine, count: &str) -> bool {
    let Ok(Ok(conn)) = tokio::time::timeout(Duration::from_secs(10), Connection::open(profile(engine), ActivityLog::default())).await
    else {
        return false;
    };
    let Ok(t) = conn.open_terminal(Borrower(9103), &ConsoleDefaults::native(engine)).await else { return false };
    let (r, _) = run(&t, count).await;
    let found = matches!(&r.outcome, Outcome::Rows(rs) if rs.cell(0, 0) == Some("4"));
    drop(t);
    conn.close().await;
    found
}

async fn lab_exists_postgres() -> bool {
    lab_has_tables(
        Engine::Postgres,
        "select count(*) from pg_tables where schemaname = 'lab' and tablename in ('cart_lines', 'reviews', 'catalog_items', 'payments')",
    )
    .await
}

async fn lab_exists_mysql() -> bool {
    lab_has_tables(
        Engine::MySql,
        "SELECT COUNT(*) FROM information_schema.TABLES WHERE TABLE_SCHEMA = 'lab' \
         AND TABLE_NAME IN ('cart_lines', 'reviews', 'catalog_items', 'payments')",
    )
    .await
}

async fn lab_exists_oracle() -> bool {
    let up = std::net::TcpStream::connect_timeout(&"127.0.0.1:1521".parse().unwrap(), Duration::from_secs(1)).is_ok();
    if !up {
        return false;
    }
    let Ok(Ok(conn)) = tokio::time::timeout(Duration::from_secs(20), Connection::open(profile(Engine::Oracle), ActivityLog::default())).await
    else {
        return false;
    };
    let Ok(t) = conn.open_terminal(Borrower(9102), &ConsoleDefaults::native(Engine::Oracle)).await else { return false };
    let (r, _) = run(&t, "select count(*) from all_tables where owner = 'LAB' and table_name = 'CART_LINES'").await;
    let found = matches!(&r.outcome, Outcome::Rows(rs) if rs.cells.first().and_then(|c| c.as_deref()) == Some("1"));
    drop(t);
    conn.close().await;
    found
}
