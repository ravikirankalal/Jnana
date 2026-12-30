//! The session and what is around it: the terminal, export, the palette,
//! Activity, closing and reopening, a session ended on the server, and a
//! restart with work open.
//!
//! Not here: waits and failures (`ctx.rs`), an engine's SQL (`dialect.rs`).

use std::time::{Duration, Instant};

use serde_json::{Value, json};

use super::{Scenario, close_connection, ensure_connected, open_table, run_in_tab, scenario, table_name};
use crate::ctx::{Ctx, Step, Stop, expect, failed};
use crate::dialect::ROWS;

pub const SCENARIOS: &[Scenario] = &[
    scenario("terminal", terminal),
    scenario("export", export),
    scenario("palette", palette),
    scenario("activity", activity),
    scenario("reopen", reopen),
    scenario("kill", kill),
    scenario("restart", restart),
];

/// What the blocks of a terminal's answer print, as one text.
fn printed(out: &Value) -> String {
    let lines: Vec<&str> = out["blocks"]
        .as_array()
        .into_iter()
        .flatten()
        .flat_map(|b| b["lines"].as_array().into_iter().flatten())
        .filter_map(|l| l["text"].as_str())
        .collect();
    lines.join("\n")
}

fn send(ctx: &mut Ctx, terminal: &Value, text: &str) -> Step<Value> {
    let out = ctx.call("terminal_send", json!({ "terminal": terminal, "text": text, "wait_ms": 20000 }))?;
    expect(out["timed_out"] == false, "the command to end", text)?;
    Ok(out)
}

fn terminal(ctx: &mut Ctx) -> Step {
    let id = ctx.connection()?;
    let log = table_name(ctx, "log");
    let rows = table_name(ctx, "rows");
    ctx.step("open a terminal")?;
    let opened = ctx.call("new_terminal", json!({ "connection": id }))?;
    expect(opened["connected"] == true, "connected", &opened)?;
    let t = opened["terminal"].clone();
    ctx.step("a query")?;
    let answer = ctx.dialect.one_value("40 + 2");
    let out = send(ctx, &t, &format!("{answer};"))?;
    expect(printed(&out).contains("42"), "42 printed", printed(&out))?;
    ctx.step("an error")?;
    let wrong = ctx.dialect.one_value("jnana_no_such_column");
    let out = send(ctx, &t, &format!("{wrong};"))?;
    expect(printed(&out).to_lowercase().contains("jnana_no_such_column"), "the server's words", printed(&out))?;
    ctx.step("a transaction, rolled back")?;
    if let Some(begin) = ctx.dialect.begin() {
        send(ctx, &t, begin)?;
    }
    let out = send(ctx, &t, &format!("INSERT INTO {log} VALUES (9);"))?;
    expect(!out["transaction"].is_null(), "an open transaction told", &out["transaction"])?;
    let out = send(ctx, &t, "ROLLBACK;")?;
    expect(out["transaction"].is_null(), "no transaction", &out["transaction"])?;
    ctx.step("a client command")?;
    let command = ctx.dialect.describe(&rows);
    let out = send(ctx, &t, &command)?;
    expect(printed(&out).to_lowercase().contains("name"), "the table described", printed(&out))
}

fn export(ctx: &mut Ctx) -> Step {
    let rows = table_name(ctx, "rows");
    let read = run_in_tab(ctx, &format!("SELECT id, name FROM {rows} ORDER BY id"), "statement")?;
    let query = read["query"].clone();
    let dir = ctx.dir();
    for format in ["csv", "json", "sql"] {
        ctx.step(&format!("export {format} and read it back"))?;
        let path = dir.join(format!("out.{format}"));
        let out = ctx.call("grid_action", json!({ "query": query, "action": "export", "format": format, "path": path.display().to_string() }))?;
        expect(out["values_not_shown"].is_null(), "every value written", &out["values_not_shown"])?;
        let text = std::fs::read_to_string(&path).map_err(|e| failed("the file", e.to_string()))?;
        let whole = match format {
            "csv" => text.lines().count() == ROWS + 1 && text.contains("row 250"),
            "json" => serde_json::from_str::<Value>(&text).ok().is_some_and(|v| v.as_array().is_some_and(|a| a.len() == ROWS)),
            _ => text.contains("INSERT") && text.contains("row 250"),
        };
        expect(whole, "all 250 rows in the file", text.chars().take(200).collect::<String>())?;
    }
    Ok(())
}

fn palette(ctx: &mut Ctx) -> Step {
    let table = table_name(ctx, "types");
    ctx.step("find the table in ⌘K")?;
    ctx.call("palette_open", json!({ "scope": "Tables", "query": table }))?;
    ctx.wait("the table listed", "palette_read", json!({}), |v| v["rows"].to_string().contains(&table))?;
    ctx.step("open it")?;
    ctx.call("palette_pick", json!({ "label": table }))?;
    ctx.wait("its tab in front", "query_read", json!({}), |v| v["table"].as_str().is_some_and(|t| t.ends_with(&table)))?;
    Ok(())
}

fn activity(ctx: &mut Ctx) -> Step {
    let marker = format!("jnana_e2e_activity_{}", std::process::id());
    let sql = ctx.dialect.one_value(&format!("'{marker}'"));
    ctx.step("send a statement")?;
    run_in_tab(ctx, &sql, "statement")?;
    ctx.step("Activity lists it as the user's")?;
    ctx.wait("the statement in Activity", "activity_read", json!({ "limit": 50 }), |v| {
        v["entries"].as_array().is_some_and(|all| all.iter().any(|e| e["origin"] == "you" && e["sql"].as_str().is_some_and(|s| s.contains(&marker))))
    })?;
    Ok(())
}

fn titles(state: &Value) -> Vec<String> {
    state["open"]
        .as_array()
        .into_iter()
        .flatten()
        .flat_map(|c| c["tabs"].as_array().into_iter().flatten())
        .filter(|t| t["kind"] == "query")
        .filter_map(|t| t["title"].as_str().map(str::to_string))
        .collect()
}

/// The titles of the tabs that are to come back: a table tab, and a query
/// tab with something in it. An empty one is not kept, on purpose.
fn kept_titles(ctx: &mut Ctx) -> Step<Vec<String>> {
    let state = ctx.call("app_state", json!({}))?;
    let tabs: Vec<Value> = state["open"]
        .as_array()
        .into_iter()
        .flatten()
        .flat_map(|c| c["tabs"].as_array().into_iter().flatten())
        .filter(|t| t["kind"] == "query")
        .cloned()
        .collect();
    let mut kept = Vec::new();
    for tab in tabs {
        let read = ctx.call("query_read", json!({ "query": tab["id"], "rows": 1 }))?;
        let empty = read["table"].is_null() && read["sql"].as_str().is_none_or(|sql| sql.trim().is_empty());
        if !empty && let Some(title) = tab["title"].as_str() {
            kept.push(title.to_string());
        }
    }
    Ok(kept)
}

fn reopen(ctx: &mut Ctx) -> Step {
    let id = ctx.connection()?;
    let table = table_name(ctx, "rows");
    open_table(ctx, &table, ROWS)?;
    let before = kept_titles(ctx)?;
    ctx.step("close the connection")?;
    close_connection(ctx)?;
    ctx.step("open it again")?;
    let out = ctx.call("connect", json!({ "connection": id }))?;
    expect(out["status"] == "connected", "connected", &out)?;
    ctx.wait("its tabs again", "app_state", json!({}), |v| {
        let now = titles(v);
        before.iter().all(|t| now.contains(t))
    })?;
    Ok(())
}

fn kill(ctx: &mut Ctx) -> Step {
    let whoami = ctx.dialect.whoami().to_string();
    ctx.step("ask the app's session who it is")?;
    let read = run_in_tab(ctx, &whoami, "statement")?;
    let query = read["query"].clone();
    let id = read["grid"]["rows"][0]["cells"][0].as_str().ok_or_else(|| failed("a session id", read["grid"].to_string()))?.to_string();
    ctx.step("end that session on the server")?;
    let kill = ctx.dialect.kill(&id);
    ctx.side.execute(&kill).map_err(|e| Stop::NotPossible(format!("this user can't end a session: {e:#}")))?;
    ctx.step("run again until it answers")?;
    let again = ctx.dialect.one_value("41 + 1");
    ctx.call("editor_set", json!({ "query": query, "text": again }))?;
    let started = Instant::now();
    let mut told = false;
    loop {
        let out = ctx.call("run", json!({ "query": query, "mode": "script", "wait_ms": 15000 }))?;
        told |= out["messages"].as_array().is_some_and(|m| m.iter().any(|m| m["session_lost"] == true || m["title"].as_str().is_some_and(|t| t.to_lowercase().contains("connect"))));
        if out["grid"]["rows"][0]["cells"][0] == "42" && out["running"] == false {
            break;
        }
        if started.elapsed() > Duration::from_secs(45) {
            return Err(failed("a run that answers 42 after reconnecting", out["messages"].to_string()));
        }
        std::thread::sleep(Duration::from_millis(500));
    }
    if !told {
        ctx.note("the lost session was not told in the tab's messages".into());
    }
    Ok(())
}

fn restart(ctx: &mut Ctx) -> Step {
    let id = ctx.connection()?;
    let table = table_name(ctx, "rows");
    open_table(ctx, &table, ROWS)?;
    // Run or not, a tab its comment names keeps that name.
    ctx.step("a tab with text run")?;
    ctx.call("new_query_tab", json!({ "connection": id, "sql": format!("-- ran work\n{}", ctx.dialect.one_value("2")), "run": true }))?;
    ctx.step("a tab with text not run")?;
    let made = ctx.call("new_query_tab", json!({ "connection": id, "sql": "-- unsaved work\nSELECT 1" }))?;
    let work = made["title"].as_str().unwrap_or_default().to_string();
    let before = kept_titles(ctx)?;
    expect(["ran work", "unsaved work"].iter().all(|name| before.iter().any(|t| t == name)), "tabs named by their comments", format!("{before:?}"))?;
    ctx.step("quit and start again")?;
    let ended = ctx.restart()?;
    expect(ended, "the app to quit by itself", "it did not")?;
    ctx.wait("the tabs back", "app_state", json!({}), |v| {
        let now = titles(v);
        before.iter().all(|t| now.contains(t))
    })?;
    ctx.step("the text is back")?;
    ctx.wait("the unsaved text", "query_read", json!({ "query": work }), |v| v["sql"].as_str().is_some_and(|s| s.contains("unsaved work")))?;
    ctx.connection = None;
    ensure_connected(ctx)
}
