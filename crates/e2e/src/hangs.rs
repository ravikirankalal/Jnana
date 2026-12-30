//! The "hangs" group: each thing done while the server is frozen
//! (`--freeze`, woken with `--wake`). It passes when the app answers within
//! its limit and keeps answering a trivial call; what it answered is noted.
//!
//! Not here: the other scenarios (`scenarios.rs`), waits (`ctx.rs`).

use std::process::Command;
use std::time::{Duration, Instant};

use serde_json::{Value, json};

use crate::ctx::{Ctx, Step, Stop, expect, failed};
use crate::scenarios::{Scenario, close_connection, editable, open_table, scenario, table_name};
use crate::silence;

pub const SCENARIOS: &[Scenario] = &[
    scenario("hang-run", run),
    scenario("hang-commit", commit),
    scenario("hang-open", open),
    scenario("hang-refresh", refresh),
    scenario("hang-connect", connect),
    scenario("hang-silence", silence),
    scenario("hang-disconnect", disconnect),
    scenario("hang-quit", quit),
];

/// Longest a call may take to come back while the server is frozen.
const LIMIT: Duration = Duration::from_secs(45);

fn shell(command: &str) -> Step {
    let ok = Command::new("sh").args(["-c", command]).status().is_ok_and(|s| s.success());
    expect(ok, "the freeze and wake commands to work", command)
}

/// Freezes the server, does `act`, looks that the app still answers, and
/// wakes the server whatever happened.
fn frozen(ctx: &mut Ctx, act: impl FnOnce(&mut Ctx) -> Step<String>) -> Step {
    let (Some(freeze), Some(wake)) = (ctx.options.freeze.clone(), ctx.options.wake.clone()) else {
        return Err(Stop::NotPossible("needs --freeze and --wake".into()));
    };
    shell(&freeze)?;
    let result = act(ctx).and_then(|said| {
        // Three looks a second apart: a window that stops later is seen too.
        for _ in 0..3 {
            let started = Instant::now();
            ctx.call_within("app_state", json!({}), Duration::from_secs(10))?;
            let took = started.elapsed();
            expect(took <= Duration::from_secs(2), "the app to answer while the server is frozen", format!("{took:?}"))?;
            std::thread::sleep(Duration::from_secs(1));
        }
        Ok(said)
    });
    let woke = shell(&wake);
    let said = result?;
    woke?;
    ctx.note(format!("while frozen: {said}"));
    Ok(())
}

fn state_of_tab(read: &Value) -> String {
    let messages: Vec<String> = read["messages"].as_array().into_iter().flatten().filter_map(|m| m["title"].as_str().map(str::to_string)).collect();
    format!("running={} waiting_for={} messages={messages:?}", read["running"], read["waiting_for"])
}

fn run(ctx: &mut Ctx) -> Step {
    let id = ctx.connection()?;
    let sql = ctx.dialect.one_value("1");
    let tab = ctx.call("new_query_tab", json!({ "connection": id, "sql": sql }))?;
    let query = tab["query"].clone();
    ctx.step("run while frozen")?;
    frozen(ctx, |ctx| {
        let out = ctx.call_within("run", json!({ "query": query, "mode": "script", "wait_ms": 8000 }), LIMIT)?;
        let said = state_of_tab(&out);
        ctx.call("press", json!({ "keys": "escape" }))?;
        Ok(said)
    })?;
    ctx.step("the tab settles once woken")?;
    let idle = ctx.call_within("wait_idle", json!({ "query": query, "timeout_ms": 30000 }), LIMIT)?;
    expect(idle["timed_out"] == false, "the tab idle", &idle)
}

fn commit(ctx: &mut Ctx) -> Step {
    let table = table_name(ctx, "edit");
    let query = open_table(ctx, &table, 5).or_else(|_| open_table(ctx, &table, 4))?;
    editable(ctx, &query)?;
    ctx.step("change a cell, then freeze and commit")?;
    ctx.call("grid_action", json!({ "query": query, "action": "edit_on" }))?;
    ctx.call("grid_action", json!({ "query": query, "action": "edit_set", "row": 0, "column": 1, "value": "frozen" }))?;
    frozen(ctx, |ctx| {
        let answer = ctx.try_call("grid_action", json!({ "query": query, "action": "edit_commit" }))?;
        let read = ctx.call("query_read", json!({ "query": query }))?;
        Ok(format!("commit: {}; {}", answer.map_or_else(|e| e, |_| "accepted".into()), state_of_tab(&read)))
    })?;
    ctx.step("roll back what is left")?;
    ctx.try_call("grid_action", json!({ "query": query, "action": "edit_rollback" }))?.ok();
    Ok(())
}

fn open(ctx: &mut Ctx) -> Step {
    let id = ctx.connection()?;
    let table = table_name(ctx, "types");
    let schema = ctx.dialect.schema.clone();
    ctx.step("open a table while frozen")?;
    let mut query = Value::Null;
    frozen(ctx, |ctx| {
        let opened = ctx.call_within("explorer_open", json!({ "connection": id, "schema": schema, "table": table }), LIMIT)?;
        query = opened["query"].clone();
        let read = ctx.call("query_read", json!({}))?;
        Ok(state_of_tab(&read))
    })?;
    // Its read is Jnana's own: it loads with nothing pressed, so a tab left
    // asking for "Try again" fails here.
    ctx.step("the table loads by itself once woken")?;
    ctx.wait("the table's row, without Try again", "query_read", json!({ "query": query, "rows": 1 }), |v| v["running"] == false && v["grid"]["row_count"] == 1)?;
    Ok(())
}

fn refresh(ctx: &mut Ctx) -> Step {
    let id = ctx.connection()?;
    ctx.step("Refresh while frozen")?;
    frozen(ctx, |ctx| {
        ctx.call("dispatch_action", json!({ "name": "jnana::RefreshSidebar" }))?;
        let read = ctx.call_within("explorer_read", json!({ "connection": id, "limit": 1 }), LIMIT)?;
        Ok(format!("catalog={} refreshing={}", read["catalog"], read["refreshing"]))
    })
}

fn connect(ctx: &mut Ctx) -> Step {
    let id = ctx.connection()?;
    close_connection(ctx)?;
    ctx.step("connect while frozen")?;
    frozen(ctx, |ctx| {
        let out = ctx.call_within("connect", json!({ "connection": id, "as_person": true }), LIMIT)?;
        Ok(format!("status={} error={} timed_out={}", out["status"], out["error"], out["timed_out"]))
    })?;
    // `connect` on a failed connection is its "Try again". The attempt made
    // while frozen may still be under way, and end in its timeout during this
    // call: then it is pressed once more, as a person would.
    ctx.step("it connects once woken")?;
    let mut out = ctx.call_within("connect", json!({ "connection": id, "as_person": true }), LIMIT)?;
    if out["status"] == "failed" {
        out = ctx.call_within("connect", json!({ "connection": id, "as_person": true }), LIMIT)?;
    }
    expect(out["status"] == "connected", "connected", &out)
}

/// Open changes through 100 s of a frozen server.
fn silence(ctx: &mut Ctx) -> Step {
    let id = ctx.connection()?;
    if ctx.options.freeze.is_none() || ctx.options.wake.is_none() {
        return Err(Stop::NotPossible("needs --freeze and --wake".into()));
    }
    let table = table_name(ctx, "silence");
    let side = ctx.side;
    side.execute(&format!("CREATE TABLE {table} (id INTEGER)")).map_err(|e| failed("the table made", format!("{e:#}")))?;
    let result = silence_on(ctx, &id, &table);
    if result.is_err() {
        // The app's sessions may still hold the table: ended, so it can go.
        ctx.restart().ok();
        ctx.connection = None;
    }
    ctx.dialect.drop_table(side, &table);
    result
}

fn silence_on(ctx: &mut Ctx, id: &str, table: &str) -> Step {
    ctx.step("a change each in a query tab and two terminals")?;
    let dialect = ctx.dialect;
    let open = silence::open(&mut |tool, args| ctx.call(tool, args), id, dialect, table)?;
    ctx.step("100 s of a frozen server")?;
    frozen(ctx, |ctx| {
        silence::through(&mut |tool, args| ctx.call(tool, args), &open)?;
        Ok("every change kept, the COMMIT waiting".into())
    })?;
    ctx.step("all three commit once woken")?;
    silence::after(&mut |tool, args| ctx.call(tool, args), &open)?;
    let sql = format!("SELECT COUNT(*) FROM {table}");
    let rows = ctx.side.value(&sql).map_err(|e| failed(sql.as_str(), format!("{e:#}")))?.unwrap_or_default();
    expect(rows == "3", "the server holding 3 rows", rows)
}

fn disconnect(ctx: &mut Ctx) -> Step {
    ctx.step("disconnect while frozen")?;
    frozen(ctx, |ctx| {
        close_connection(ctx)?;
        let state = ctx.call("app_state", json!({}))?;
        Ok(format!("open={}", state["open"].as_array().map_or(0, Vec::len)))
    })?;
    ctx.connection = None;
    Ok(())
}

/// The app ends, or says why not; either way it answers.
fn quit(ctx: &mut Ctx) -> Step {
    let (Some(freeze), Some(wake)) = (ctx.options.freeze.clone(), ctx.options.wake.clone()) else {
        return Err(Stop::NotPossible("needs --freeze and --wake".into()));
    };
    ctx.step("quit while frozen")?;
    shell(&freeze)?;
    let ended = ctx.quit_within(Duration::from_secs(20));
    let answers = if ended { None } else { Some(ctx.call_within("app_state", json!({}), Duration::from_secs(5)).is_ok()) };
    shell(&wake)?;
    match answers {
        None => ctx.note("it quit while the server was frozen".into()),
        Some(true) => ctx.note("it did not quit but still answers (a question open?)".into()),
        Some(false) => return Err(failed("the app to quit or answer within 20 s", "neither")),
    }
    // A new app for whatever comes after.
    ctx.restart()?;
    ctx.connection = None;
    Ok(())
}
