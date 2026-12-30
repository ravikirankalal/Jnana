//! The scenarios, written once in the app's terms and run on every database,
//! and what they share. Here: connect, rows, every type, hard values, an
//! error, a cancel, a script, a table tab; `edit` has changing data and
//! structure, `session` the terminal, export, ⌘K, Activity and the session.
//!
//! Not here: an engine's SQL (`dialect.rs`), waits and failures (`ctx.rs`),
//! the server frozen (`hangs.rs`), measuring (`speed.rs`).

mod edit;
mod session;

use std::time::{Duration, Instant};

use serde_json::{Value, json};

use crate::ctx::{Ctx, Step, expect, failed};
use crate::databases::engine_word;
use crate::dialect::{NON_LATIN, ROWS};

pub struct Scenario {
    pub name: &'static str,
    /// Makes the connection itself; the others are given it open.
    pub connects: bool,
    pub run: fn(&mut Ctx) -> Step,
}

pub const fn scenario(name: &'static str, run: fn(&mut Ctx) -> Step) -> Scenario {
    Scenario { name, connects: false, run }
}

/// Every scenario of the usual run, in order.
pub fn all() -> impl Iterator<Item = &'static Scenario> {
    FIRST.iter().chain(edit::SCENARIOS).chain(session::SCENARIOS)
}

/// A fixture table's name.
pub fn table_name(ctx: &Ctx, what: &str) -> String {
    ctx.dialect.table(what)
}

/// Opens `table`'s tab and waits for its `rows`; gives the tab's id.
pub fn open_table(ctx: &mut Ctx, table: &str, rows: usize) -> Step<Value> {
    let id = ctx.connection()?;
    let schema = ctx.dialect.schema.clone();
    ctx.step("open the table")?;
    let opened = ctx.call("explorer_open", json!({ "connection": id, "schema": schema, "table": table }))?;
    let query = opened["query"].clone();
    expect(!query.is_null(), "a table tab", &opened)?;
    // A tab still open, or kept over a restart, comes with the filter and sort
    // left on it, by design: taken off as its "Clear all" does.
    ctx.wait("the table loaded", "query_read", json!({ "query": query, "rows": 1 }), |v| v["running"] == false && !v["grid"].is_null())?;
    ctx.call("grid_action", json!({ "query": query, "action": "clear", "rows": 1 }))?;
    ctx.wait("its rows", "query_read", json!({ "query": query, "rows": 1000 }), |v| v["running"] == false && v["grid"]["row_count"] == rows)?;
    Ok(query)
}

/// Waits, as a person would, until the table's rows can be edited: Edit is off
/// while that is being checked.
pub fn editable(ctx: &mut Ctx, query: &Value) -> Step {
    let started = Instant::now();
    ctx.wait("Edit to be available", "query_read", json!({ "query": query, "rows": 1 }), |v| v["edit"]["availability"] == "enabled" || v["edit"]["on"] == true)?;
    if started.elapsed() > Duration::from_secs(2) {
        ctx.note(format!("Edit was available only after {:.1} s", started.elapsed().as_secs_f64()));
    }
    Ok(())
}

/// Closes the connection as ⌘K's "Close connection" does, answering its
/// question when it asks.
pub fn close_connection(ctx: &mut Ctx) -> Step {
    let id = ctx.connection()?;
    ctx.call("palette_open", json!({ "scope": "Actions", "query": "Close connection" }))?;
    ctx.call("palette_pick", json!({ "label": "Close connection" }))?;
    // A question is open when the tab is still there: ↵ answers it.
    let state = ctx.call("app_state", json!({}))?;
    if state["open"].to_string().contains(&id) {
        ctx.call("press", json!({ "keys": "enter" }))?;
    }
    ctx.wait("the connection closed", "app_state", json!({}), |v| !v["open"].to_string().contains(&id))?;
    Ok(())
}

const FIRST: &[Scenario] = &[
    Scenario { name: "connect", connects: true, run: connect },
    scenario("select", select),
    scenario("types", types),
    scenario("values", values),
    scenario("error", error),
    scenario("cancel", cancel),
    scenario("script", script),
    scenario("table", table),
];

/// Adds the database's connection and connects it, unless already done.
pub fn ensure_connected(ctx: &mut Ctx) -> Step {
    if ctx.connection.is_some() {
        return Ok(());
    }
    ctx.step("add the connection")?;
    let db = ctx.db;
    let added = ctx.call(
        "add_connection",
        json!({
            "name": db.name, "engine": engine_word(db.engine), "host": db.host, "port": db.port,
            "database": db.database, "user": db.user, "password": db.password,
        }),
    )?;
    let id = added["id"].as_str().ok_or_else(|| failed("an id", added.to_string()))?.to_string();
    ctx.step("connect")?;
    let connected = ctx.call("connect", json!({ "connection": id }))?;
    expect(connected["status"] == "connected", "status connected", &connected)?;
    ctx.connection = Some(id);
    Ok(())
}

fn connect(ctx: &mut Ctx) -> Step {
    ctx.connection = None;
    ensure_connected(ctx)?;
    let id = ctx.connection()?;
    ctx.step("the window names it connected")?;
    let state = ctx.call("app_state", json!({}))?;
    let shown = state["connections"].as_array().is_some_and(|all| all.iter().any(|c| c["id"] == id.as_str() && c["status"] == "connected"));
    expect(shown && state["active"] == id.as_str(), "the connection active and connected", &state)?;
    ctx.step("the tables are listed")?;
    let rows = ctx.dialect.table("rows");
    let schema = ctx.dialect.schema.clone();
    ctx.wait("the fixture table in the catalog", "explorer_read", json!({ "connection": id, "schema": schema, "limit": 5000 }), |v| {
        v["schemas"].to_string().contains(&format!("\"{rows}\""))
    })?;
    ctx.picture("connected");
    Ok(())
}

/// Runs `sql` in a new query tab and gives what the tab then says.
pub fn run_in_tab(ctx: &mut Ctx, sql: &str, mode: &str) -> Step<Value> {
    let id = ctx.connection()?;
    let out = ctx.call("new_query_tab", json!({ "connection": id, "sql": sql, "run": true, "mode": mode, "rows": 1000 }))?;
    expect(out["timed_out"] == false, "the run to end", &out["running"])?;
    Ok(out)
}

fn cell(read: &Value, row: usize, column: usize) -> &Value {
    &read["grid"]["rows"][row]["cells"][column]
}

fn ran_clean(read: &Value) -> Step {
    let errors: Vec<&Value> = read["messages"].as_array().into_iter().flatten().filter(|m| m["tone"] == "Error").collect();
    expect(errors.is_empty(), "no error message", json!(errors))
}

fn select(ctx: &mut Ctx) -> Step {
    let table = ctx.dialect.table("rows");
    ctx.step("run a SELECT")?;
    let read = run_in_tab(ctx, &format!("SELECT id, name FROM {table} ORDER BY id"), "statement")?;
    ran_clean(&read)?;
    ctx.step("read the rows")?;
    expect(read["grid"]["row_count"] == ROWS, "250 rows", &read["grid"]["row_count"])?;
    expect(cell(&read, 0, 0) == "1" && cell(&read, 0, 1) == "row 1", "the first row 1, row 1", &read["grid"]["rows"][0])?;
    expect(cell(&read, ROWS - 1, 1) == "row 250", "the last row 250", &read["grid"]["rows"][ROWS - 1])
}

fn types(ctx: &mut Ctx) -> Step {
    let table = ctx.dialect.table("types");
    let cases = ctx.dialect.types();
    ctx.step("select every type")?;
    let read = run_in_tab(ctx, &format!("SELECT * FROM {table}"), "statement")?;
    ran_clean(&read)?;
    ctx.step("every value is shown")?;
    expect(read["grid"]["values_not_shown"].is_null(), "every value shown", &read["grid"]["values_not_shown"])?;
    let mut wrong = Vec::new();
    for (at, case) in cases.iter().enumerate() {
        match cell(&read, 0, at).as_str() {
            None => wrong.push(format!("{} ({}): shown as NULL", case.column, case.ddl)),
            Some(shown) => {
                if case.shows.is_some_and(|words| !shown.contains(words)) {
                    wrong.push(format!("{} ({}): shown as {shown:?}, expected {:?}", case.column, case.ddl, case.shows.unwrap_or_default()));
                }
            }
        }
    }
    expect(wrong.is_empty(), "each type shown", wrong.join("; "))?;
    ctx.picture("types");
    ctx.step("copy every value")?;
    let copied = ctx.call("grid_action", json!({ "action": "copy", "format": "tsv" }))?;
    let text = copied["text"].as_str().unwrap_or_default();
    let missing: Vec<&str> = cases.iter().filter(|c| c.shows.is_some_and(|words| !text.contains(words) && !text.contains(&words.replace('"', "\"\"")))).map(|c| c.column).collect();
    // MySQL and MariaDB round FLOAT columns as they print them, and the copy
    // says so; any other note is a value left out.
    let note = copied["values_not_shown"].as_str().unwrap_or_default();
    let rounded = ctx.dialect.engine == jnana_db::Engine::MySql && note == jnana_db::FLOAT_ROUNDED;
    expect(missing.is_empty() && (note.is_empty() || rounded), "each value in the copied text", format!("missing {missing:?}; {note}"))
}

fn values(ctx: &mut Ctx) -> Step {
    let table = ctx.dialect.table("text");
    ctx.step("select NULL, empty, long and non-Latin")?;
    let read = run_in_tab(ctx, &format!("SELECT id, v FROM {table} ORDER BY id"), "statement")?;
    ran_clean(&read)?;
    ctx.step("each is told as it is")?;
    expect(cell(&read, 0, 1).is_null(), "NULL as null", cell(&read, 0, 1))?;
    if ctx.dialect.empty_is_null() {
        expect(cell(&read, 1, 1).is_null(), "Oracle's empty string as null", cell(&read, 1, 1))?;
    } else {
        expect(cell(&read, 1, 1) == "", "the empty string, not null", cell(&read, 1, 1))?;
    }
    let long = cell(&read, 2, 1).as_str().map_or(0, str::len);
    expect(long == ctx.dialect.long(), "the long value whole", format!("{long} characters"))?;
    expect(cell(&read, 3, 1) == NON_LATIN, "the non-Latin text unchanged", cell(&read, 3, 1))?;
    ctx.step("copy them")?;
    let copied = ctx.call("grid_action", json!({ "action": "copy", "format": "json" }))?;
    let text = copied["text"].as_str().unwrap_or_default();
    expect(text.contains("知識") && text.contains("null"), "the text and a null in the JSON", text.chars().take(200).collect::<String>())
}

fn error(ctx: &mut Ctx) -> Step {
    let table = ctx.dialect.table("rows");
    ctx.step("run a statement with a wrong column")?;
    let read = run_in_tab(ctx, &format!("SELECT id,\n  jnana_no_such_column\nFROM {table}"), "statement")?;
    ctx.step("the error says what is wrong")?;
    let messages = read["messages"].to_string().to_lowercase();
    let failed_output = read["outputs"].as_array().is_some_and(|o| o.iter().any(|r| r["body"] == "error"));
    expect(failed_output && messages.contains("jnana_no_such_column"), "an error naming the column", &read["messages"])?;
    ctx.picture("error");
    // MySQL's protocol gives no position, and Oracle's driver drops it.
    if ctx.dialect.engine == jnana_db::Engine::Postgres {
        ctx.step("the error says where it is")?;
        let at = read["outputs"].as_array().into_iter().flatten().find(|r| r["body"] == "error").map_or(Value::Null, |r| r["error_at"].clone());
        expect(at["line"] == 2 && at["col"] == 3, "line 2, column 3", &at)?;
    }
    Ok(())
}

fn cancel(ctx: &mut Ctx) -> Step {
    let slow = ctx.dialect.slow().to_string();
    let id = ctx.connection()?;
    ctx.step("start a thirty-second statement")?;
    let tab = ctx.call("new_query_tab", json!({ "connection": id, "sql": slow }))?;
    let query = tab["query"].clone();
    let started = Instant::now();
    let run = ctx.call("run", json!({ "query": query, "mode": "script", "wait_ms": 1500 }))?;
    expect(run["timed_out"] == true && run["running"] == true, "it is still running", &run["messages"])?;
    ctx.step("cancel it with Esc")?;
    ctx.call("press", json!({ "keys": "escape" }))?;
    let idle = ctx.call("wait_idle", json!({ "query": query, "timeout_ms": 15000 }))?;
    expect(idle["timed_out"] == false, "the tab idle within 15 s of Esc", &idle)?;
    let took = started.elapsed();
    expect(took < Duration::from_secs(25), "it stopped before its end", format!("{took:?}"))?;
    ctx.step("the session still answers")?;
    let after = ctx.dialect.one_value("41 + 1");
    let read = run_in_tab(ctx, &after, "statement")?;
    ran_clean(&read)?;
    expect(cell(&read, 0, 0) == "42", "42", cell(&read, 0, 0))
}

fn script(ctx: &mut Ctx) -> Step {
    let table = ctx.dialect.table("log");
    let second = ctx.dialect.one_value("2");
    let sql = format!("INSERT INTO {table} VALUES (1);\nSELECT id FROM {table};\n{second}{}", ctx.dialect.script_end());
    ctx.step("run a script")?;
    let read = run_in_tab(ctx, &sql, "script")?;
    ran_clean(&read)?;
    ctx.step("each statement has its result")?;
    let bodies: Vec<&str> = read["outputs"].as_array().into_iter().flatten().filter_map(|r| r["body"].as_str()).collect();
    expect(bodies.len() >= 3 && bodies[..3] == ["affected", "rows", "rows"], "affected, rows, rows", format!("{bodies:?}"))?;
    expect(read["outputs"][0]["affected"] == 1 && read["outputs"][1]["rows"] == 1, "one row written and read", &read["outputs"])
}

fn table(ctx: &mut Ctx) -> Step {
    let id = ctx.connection()?;
    let table = ctx.dialect.table("rows");
    let schema = ctx.dialect.schema.clone();
    ctx.step("open the table")?;
    let opened = ctx.call("explorer_open", json!({ "connection": id, "schema": schema, "table": table }))?;
    let query = opened["query"].clone();
    expect(!query.is_null(), "a table tab", &opened)?;
    let read = json!({ "query": query, "rows": 1000 });
    ctx.wait("its rows", "query_read", read.clone(), |v| v["running"] == false && v["grid"]["row_count"] == ROWS)?;
    ctx.picture("table");
    ctx.step("sort by id, descending")?;
    ctx.call("grid_action", json!({ "query": query, "action": "sort", "column": 0, "desc": true }))?;
    ctx.wait("250 first", "query_read", read.clone(), |v| v["running"] == false && v["grid"]["rows"][0]["cells"][0] == "250")?;
    ctx.step("find in results")?;
    // "row 24" and "row 240" to "row 249".
    let found = ctx.call("grid_action", json!({ "query": query, "action": "find", "text": "row 24" }))?;
    let label = found["find"]["label"].as_str().unwrap_or_default();
    expect(label.ends_with("11"), "11 matches", &found["find"])?;
    ctx.call("press", json!({ "keys": "escape" }))?;
    ctx.step("filter by name")?;
    ctx.call("grid_action", json!({ "query": query, "action": "filter", "column": 1, "value": "row 7" }))?;
    let filtered = ctx.wait("one row", "query_read", read, |v| v["running"] == false && v["grid"]["row_count"] == 1)?;
    expect(cell(&filtered, 0, 0) == "7", "row 7", &filtered["grid"]["rows"])?;
    ctx.picture("table-filtered");
    ctx.step("load more of a long result")?;
    let long = run_in_tab(ctx, &format!("SELECT a.id AS one, b.id AS two FROM {table} a, {table} b"), "statement")?;
    ran_clean(&long)?;
    expect(long["grid"]["truncated"] == true, "a result cut at the row limit", &long["grid"]["row_count"])?;
    let before = long["grid"]["fetched_rows"].as_u64().unwrap_or(0);
    let more = ctx.call("grid_action", json!({ "query": long["query"], "action": "load_more", "rows": 1 }))?;
    let after = more["grid"]["fetched_rows"].as_u64().unwrap_or(0);
    expect(after > before, &format!("more than {before} rows"), after)?;
    Ok(())
}
