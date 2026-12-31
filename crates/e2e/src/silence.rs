//! A long silence with changes open: a row each from a query tab and two
//! terminals, none committed, then a server that says nothing for longer than
//! Jnana's own check of an idle session, and every change still there to
//! commit when it answers again.
//!
//! Not here: how the server is silenced and what it holds after (`hangs.rs`,
//! `ssh.rs`).

use std::time::{Duration, Instant};

use serde_json::{Value, json};

use crate::app::POLL;
use crate::ctx::{Step, expect, failed};
use crate::dialect::Dialect;

/// Longer than Jnana's check of an idle session, at 60 s.
const SILENCE: Duration = Duration::from_secs(100);
/// When one terminal commits, into the silence.
const COMMIT_AT: Duration = Duration::from_secs(80);
/// Words of the line a statement waiting on a silent server shows.
const WAITS: &str = "answering. This will run when it does";

/// How a group calls the app's tools.
type Call<'a> = dyn FnMut(&str, Value) -> Step<Value> + 'a;

/// The three places holding a change.
pub struct Open {
    query: Value,
    /// The terminal that sends nothing during the silence.
    idle: Value,
    /// The terminal that commits during it.
    busy: Value,
}

fn no_errors(out: &Value) -> Step {
    let failed = out["messages"].as_array().into_iter().flatten().any(|m| m["tone"] == "Error");
    expect(!failed, "no error", &out["messages"])
}

fn send(call: &mut Call, terminal: &Value, text: &str) -> Step<Value> {
    let out = call("terminal_send", json!({ "terminal": terminal, "text": text, "wait_ms": 20000 }))?;
    expect(out["timed_out"] == false, "the command to end", text)?;
    Ok(out)
}

/// The last block of a terminal's answer holds no error line.
fn no_error_line(out: &Value) -> Step {
    let last = out["blocks"].as_array().and_then(|b| b.last());
    let failed = last.into_iter().flat_map(|b| b["lines"].as_array().into_iter().flatten()).any(|l| l["kind"] == "Error");
    expect(!failed, "no error in the terminal", last.cloned().unwrap_or_default())
}

fn terminal(call: &mut Call, connection: &str, dialect: &Dialect, table: &str, value: u32) -> Step<Value> {
    let out = call("new_terminal", json!({ "connection": connection }))?;
    expect(out["connected"] == true, "a terminal connected", &out)?;
    let terminal = out["terminal"].clone();
    if let Some(begin) = dialect.begin() {
        send(call, &terminal, begin)?;
    }
    let out = send(call, &terminal, &format!("INSERT INTO {table} VALUES ({value});"))?;
    expect(!out["transaction"].is_null(), "an open transaction", &out)?;
    Ok(terminal)
}

/// One row (1, 2 and 3) from each place into `table`, none committed.
pub fn open(call: &mut Call, connection: &str, dialect: &Dialect, table: &str) -> Step<Open> {
    let sql = format!("INSERT INTO {table} VALUES (1)");
    let out = call("new_query_tab", json!({ "connection": connection, "sql": sql, "run": true, "mode": "script" }))?;
    expect(out["timed_out"] == false, "the insert to end", &out)?;
    no_errors(&out)?;
    let query = out["query"].clone();
    let idle = terminal(call, connection, dialect, table, 2)?;
    let busy = terminal(call, connection, dialect, table, 3)?;
    Ok(Open { query, idle, busy })
}

/// Watches the silence through: nothing is closed and nothing forgotten, and
/// a COMMIT sent into it says it waits. The server is silent already.
pub fn through(call: &mut Call, open: &Open) -> Step {
    let started = Instant::now();
    let mut sent = false;
    while started.elapsed() < SILENCE {
        for terminal in [&open.idle, &open.busy] {
            let read = call("terminal_read", json!({ "terminal": terminal }))?;
            expect(read["link_state"] == "open" && !read["transaction"].is_null(), "both terminals open, their changes kept", &read)?;
        }
        if !sent && started.elapsed() >= COMMIT_AT {
            sent = true;
            let out = call("terminal_send", json!({ "terminal": open.busy, "text": "COMMIT;", "wait_ms": 4000 }))?;
            expect(out["timed_out"] == true, "the COMMIT waiting", &out)?;
            expect(out["blocks"].to_string().contains(WAITS), "the COMMIT saying it runs when the server answers", &out["blocks"])?;
        }
        std::thread::sleep(Duration::from_secs(2));
    }
    Ok(())
}

/// The server answers again: the waiting COMMIT ends by itself, and the other
/// two commit.
pub fn after(call: &mut Call, open: &Open) -> Step {
    let started = Instant::now();
    loop {
        let read = call("terminal_read", json!({ "terminal": open.busy }))?;
        if read["running"] == false {
            expect(read["transaction"].is_null(), "the waiting COMMIT done", &read)?;
            no_error_line(&read)?;
            break;
        }
        if started.elapsed() > Duration::from_secs(40) {
            return Err(failed("the waiting COMMIT to end within 40 s", read["blocks"].to_string()));
        }
        std::thread::sleep(POLL);
    }
    let out = send(call, &open.idle, "COMMIT;")?;
    expect(out["transaction"].is_null(), "the idle terminal committed", &out)?;
    no_error_line(&out)?;
    call("editor_set", json!({ "query": open.query, "text": "COMMIT" }))?;
    let out = call("run", json!({ "query": open.query, "mode": "script" }))?;
    expect(out["timed_out"] == false, "the query tab's COMMIT to end", &out)?;
    no_errors(&out)
}
