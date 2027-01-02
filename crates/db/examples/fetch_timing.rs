//! Times a 100,000-row fetch per engine against the local development servers
//! (see CLAUDE.md), collected and streamed.
//!
//!     cargo run --release -p jnana-db --example fetch_timing [pg|mysql|oracle ...]

use std::time::Instant;

use jnana_db::{ActivityLog, Connection, ConnectionProfile, Engine, Outcome, StreamEvent, fmt};

const ROWS: usize = 100_000;

fn profile(engine: Engine) -> ConnectionProfile {
    let mut p = ConnectionProfile::new(engine);
    p.password = "jnana".into();
    match engine {
        Engine::Postgres => p.database = "shop".into(),
        Engine::MySql => {
            p.host = "127.0.0.1".into();
            p.user = "jnana".into();
            p.database = "shop".into();
        }
        Engine::Oracle => p.user = "jnana".into(),
    }
    p
}

fn query(engine: Engine) -> &'static str {
    match engine {
        Engine::Postgres => "SELECT * FROM orders LIMIT 100000",
        Engine::MySql => "SELECT * FROM orders LIMIT 100000",
        Engine::Oracle => "SELECT c.* FROM customers c CROSS JOIN (SELECT LEVEL FROM dual CONNECT BY LEVEL <= 5)",
    }
}

async fn time(engine: Engine) -> anyhow::Result<()> {
    let conn = Connection::open(profile(engine), ActivityLog::default()).await?;
    let sql = query(engine);

    let started = Instant::now();
    let Some(results) = ({ let s1 = conn.session(jnana_db::SessionId::FIRST).expect("S1"); let (_h, done) = s1.start_script(sql, ROWS, jnana_db::RunRequest::you()); done.await?.ran() }) else { anyhow::bail!("not run") };
    let total = started.elapsed();
    let (rows, cols) = match &results[0].outcome {
        Outcome::Rows(rs) => (rs.row_count(), rs.columns.len()),
        other => anyhow::bail!("{other:?}"),
    };
    println!(
        "{:<10} collect  {} rows × {cols} cols in {} ({:.0} rows/s)",
        engine.label(),
        fmt::count(rows as u64),
        fmt::duration(total),
        rows as f64 / total.as_secs_f64()
    );

    let (tx, mut rx) = tokio::sync::mpsc::channel(32);
    let runner = conn.clone();
    let started = Instant::now();
    let s1 = runner.session(jnana_db::SessionId::FIRST).expect("S1");
    let (_handle, task) = s1.start_streaming(sql, ROWS, jnana_db::RunRequest::you(), tx);
    let (mut first, mut chunks, mut cells) = (None, 0usize, 0usize);
    while let Some(ev) = rx.recv().await {
        if let StreamEvent::Rows { cells: c, .. } = ev {
            first.get_or_insert_with(|| started.elapsed());
            chunks += 1;
            cells += c.len();
        }
    }
    task.await?;
    let total = started.elapsed();
    println!(
        "{:<10} stream   first rows after {}, {} cells in {chunks} chunks, total {}",
        engine.label(),
        first.map(fmt::duration).unwrap_or_else(|| "-".into()),
        fmt::count(cells as u64),
        fmt::duration(total)
    );
    conn.close().await;
    Ok(())
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let engines: Vec<Engine> = if args.is_empty() {
        Engine::ALL.to_vec()
    } else {
        args.iter()
            .filter_map(|a| match a.as_str() {
                "pg" | "postgres" => Some(Engine::Postgres),
                "mysql" | "my" => Some(Engine::MySql),
                "oracle" | "ora" => Some(Engine::Oracle),
                _ => None,
            })
            .collect()
    };
    jnana_db::runtime().block_on(async {
        for engine in engines {
            if let Err(e) = time(engine).await {
                println!("{:<10} skipped: {e:#}", engine.label());
            }
        }
    });
}
