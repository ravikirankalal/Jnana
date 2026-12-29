//! "speed": numbers only. Each is measured three times on a fresh app and the
//! median printed: start, connect, first rows, open a table, 100,000 and
//! 1,000,000 rows, sorting them, 20,000 tables in the panel, memory.
//!
//! Not here: pass or fail (the scenarios), the printed table (`report.rs`).

use std::path::Path;
use std::time::{Duration, Instant};

use serde_json::{Value, json};
use tokio::runtime::Runtime;

use crate::app::{App, CallError, POLL};
use crate::databases::{Database, Side, engine_word};
use crate::dialect::Dialect;
use crate::report::Report;

const RUNS: usize = 3;
const LONG: Duration = Duration::from_secs(900);

struct Measures {
    order: Vec<&'static str>,
    values: std::collections::HashMap<&'static str, Vec<u64>>,
}

impl Measures {
    fn add(&mut self, metric: &'static str, value: u64) {
        if !self.order.contains(&metric) {
            self.order.push(metric);
        }
        self.values.entry(metric).or_default().push(value);
    }
}

fn median(values: &mut [u64]) -> u64 {
    values.sort_unstable();
    values[values.len() / 2]
}

fn call(app: &mut App, tool: &str, args: Value) -> anyhow::Result<Value> {
    app.call(tool, args, LONG).map_err(|e: CallError| anyhow::anyhow!("{tool}: {e}"))
}

fn until(app: &mut App, tool: &str, args: Value, done: impl Fn(&Value) -> bool) -> anyhow::Result<()> {
    let started = Instant::now();
    while !done(&call(app, tool, args.clone())?) {
        anyhow::ensure!(started.elapsed() < LONG, "{tool}: not done in {LONG:?}");
        std::thread::sleep(POLL);
    }
    Ok(())
}

fn ms(since: Instant) -> u64 {
    since.elapsed().as_millis() as u64
}

fn one_run(bin: &Path, db: &Database, dialect: &Dialect, dir: &Path, tables: usize, measures: &mut Measures) -> anyhow::Result<()> {
    let _ = std::fs::remove_dir_all(dir);
    let started = Instant::now();
    let mut app = App::start(bin, dir)?;
    measures.add("start to first answer (ms)", ms(started));
    let added = call(
        &mut app,
        "add_connection",
        json!({ "name": db.name, "engine": engine_word(db.engine), "host": db.host, "port": db.port, "database": db.database, "user": db.user, "password": db.password }),
    )?;
    let id = added["id"].as_str().unwrap_or_default().to_string();
    call(&mut app, "preferences_set", json!({ "key": "row_limit", "value": 1_000_000 }))?;

    let started = Instant::now();
    let connected = call(&mut app, "connect", json!({ "connection": id }))?;
    anyhow::ensure!(connected["status"] == "connected", "connect: {connected}");
    measures.add("connect (ms)", ms(started));

    if tables > 0 {
        let started = Instant::now();
        until(&mut app, "explorer_read", json!({ "connection": id, "schema": dialect.schema, "limit": 1 }), |v| {
            v["catalog"] == "ready" && v["schemas"][0]["count"].as_u64().is_some_and(|n| n as usize >= tables)
        })?;
        measures.add("tables listed in the panel (ms)", ms(started));
    }

    let first = dialect.one_value("1");
    let started = Instant::now();
    call(&mut app, "new_query_tab", json!({ "connection": id, "sql": first, "run": true }))?;
    measures.add("first rows (ms)", ms(started));

    let rows = dialect.table("rows");
    let started = Instant::now();
    let opened = call(&mut app, "explorer_open", json!({ "connection": id, "schema": dialect.schema, "table": rows }))?;
    let query = opened["query"].clone();
    until(&mut app, "query_read", json!({ "query": query, "rows": 1 }), |v| v["running"] == false && v["grid"]["row_count"].as_u64().is_some_and(|n| n > 0))?;
    measures.add("open a table (ms)", ms(started));

    let big = dialect.table("big");
    for (load, sort, find, n) in [
        ("100,000 rows loaded (ms)", "sort 100,000 (ms)", "find in 100,000 (ms)", 100_000),
        ("1,000,000 rows loaded (ms)", "sort 1,000,000 (ms)", "find in 1,000,000 (ms)", 1_000_000),
    ] {
        let sql = dialect.first(&big, n);
        let tab = call(&mut app, "new_query_tab", json!({ "connection": id, "sql": sql }))?;
        let query = tab["query"].clone();
        let started = Instant::now();
        let out = call(&mut app, "run", json!({ "query": query, "mode": "script", "wait_ms": LONG.as_millis() as u64, "rows": 1 }))?;
        anyhow::ensure!(out["grid"]["row_count"].as_u64() == Some(n as u64), "{n} rows expected, {} loaded", out["grid"]["row_count"]);
        measures.add(load, ms(started));
        let started = Instant::now();
        call(&mut app, "grid_action", json!({ "query": query, "action": "sort", "column": 1, "desc": true, "rows": 1 }))?;
        // The tool answers before the rows are in order: the last name first.
        let last = format!("row {}", n - 1);
        until(&mut app, "query_read", json!({ "query": query, "rows": 1 }), |v| v["grid"]["rows"][0]["cells"][1] == last.as_str())?;
        measures.add(sort, ms(started));
        let started = Instant::now();
        call(&mut app, "grid_action", json!({ "query": query, "action": "find", "text": "row 99999", "rows": 1 }))?;
        measures.add(find, ms(started));
    }
    if let Some(mb) = app.memory_mb() {
        measures.add("memory at the end (MB)", mb);
    }
    app.quit();
    Ok(())
}

/// Measures every database in turn and leaves the medians in `report`.
pub fn run(runtime: &Runtime, bin: &Path, db: &Database, tables: usize, report: &mut Report) {
    let dialect = Dialect::new(db);
    let side = match Side::open(runtime, db) {
        Ok(side) => side,
        Err(e) => return report.note(format!("{}: not reachable: {e:#}", db.name)),
    };
    let names: Vec<String> = (0..tables).map(|n| dialect.table(&format!("n{n:05}"))).collect();
    let big = dialect.table("big");
    let mut measures = Measures { order: Vec::new(), values: Default::default() };
    let outcome = (|| -> anyhow::Result<()> {
        dialect.make(&side)?;
        eprintln!("  {}: a million rows and {tables} tables", db.name);
        dialect.make_big(&side, &big)?;
        for name in &names {
            side.execute(&format!("CREATE TABLE {name} (id integer)"))?;
        }
        let dir = std::env::temp_dir().join(format!("je-{}-{}", std::process::id(), db.name));
        for n in 1..=RUNS {
            eprintln!("  {}: run {n} of {RUNS}", db.name);
            one_run(bin, db, &dialect, &dir, tables, &mut measures)?;
        }
        let _ = std::fs::remove_dir_all(&dir);
        Ok(())
    })();
    if let Err(e) = outcome {
        report.note(format!("{}: speed stopped: {e:#}", db.name));
    }
    for name in &names {
        dialect.drop_table(&side, name);
    }
    dialect.drop_table(&side, &big);
    dialect.drop_all(&side);
    for metric in measures.order {
        if let Some(values) = measures.values.get_mut(metric) {
            report.number(metric, &db.name, median(values));
        }
    }
}
