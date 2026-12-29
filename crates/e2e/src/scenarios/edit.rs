//! Changing data and structure: cells, rows, commit and roll back, a foreign
//! key there and back, Table details, Edit schema.
//!
//! Not here: waits and failures (`ctx.rs`), an engine's SQL (`dialect.rs`).

use std::time::{Duration, Instant};

use serde_json::{Value, json};

use super::{Scenario, open_table, scenario, table_name};
use crate::ctx::{Ctx, Step, Stop, expect, failed};

pub const SCENARIOS: &[Scenario] = &[scenario("edit", edit), scenario("follow", follow), scenario("details", details), scenario("schema", schema)];

/// Waits until our own session reads `want` from the server.
fn server_says(ctx: &mut Ctx, sql: &str, want: &str) -> Step {
    let started = Instant::now();
    loop {
        let got = ctx.side.value(sql).map_err(|e| failed(sql, format!("{e:#}")))?.unwrap_or_default();
        if got == want {
            return Ok(());
        }
        if started.elapsed() > Duration::from_secs(10) {
            return Err(failed(format!("the server holding {want:?}"), format!("{got:?} from {sql}")));
        }
        std::thread::sleep(crate::app::POLL);
    }
}

/// Edit mode on by its action, which also puts the keyboard in the grid, and
/// one cell selected in `column`.
fn keyboard_in_grid(ctx: &mut Ctx, query: &Value, column: u64) -> Step {
    ctx.call("dispatch_action", json!({ "name": "jnana::ToggleEditMode" }))?;
    ctx.call("press", json!({ "keys": "down" }))?;
    for _ in 0..4 {
        let read = ctx.call("query_read", json!({ "query": query }))?;
        if read["grid"]["selected_cell"]["column"] == column {
            return Ok(());
        }
        ctx.call("press", json!({ "keys": "right" }))?;
    }
    let read = ctx.call("query_read", json!({ "query": query }))?;
    Err(failed(format!("a cell selected in column {column}"), read["grid"]["selected_cell"].to_string()))
}

fn edit(ctx: &mut Ctx) -> Step {
    let table = table_name(ctx, "edit");
    let name_of_1 = format!("SELECT name FROM {table} WHERE id = 1");
    let count = format!("SELECT COUNT(*) FROM {table}");
    let query = open_table(ctx, &table, 5)?;
    ctx.step("change a cell")?;
    ctx.call("grid_action", json!({ "query": query, "action": "edit_on" }))?;
    ctx.call("grid_action", json!({ "query": query, "action": "edit_set", "row": 0, "column": 1, "value": "changed" }))?;
    expect(ctx.side.value(&name_of_1).ok().flatten().as_deref() == Some("row 1"), "nothing kept before COMMIT", "it is")?;
    ctx.step("commit")?;
    ctx.call("grid_action", json!({ "query": query, "action": "edit_commit" }))?;
    server_says(ctx, &name_of_1, "changed")?;
    ctx.step("change and roll back")?;
    ctx.call("grid_action", json!({ "query": query, "action": "edit_on" }))?;
    ctx.call("grid_action", json!({ "query": query, "action": "edit_set", "row": 0, "column": 1, "value": "gone" }))?;
    ctx.call("grid_action", json!({ "query": query, "action": "edit_rollback" }))?;
    server_says(ctx, &name_of_1, "changed")?;
    ctx.step("delete a row and commit")?;
    ctx.call("grid_action", json!({ "query": query, "action": "edit_done" }))?;
    keyboard_in_grid(ctx, &query, 1)?;
    ctx.call("dispatch_action", json!({ "name": "jnana::DeleteRows" }))?;
    ctx.call("grid_action", json!({ "query": query, "action": "edit_commit" }))?;
    server_says(ctx, &count, "4")?;
    ctx.gap("adding a row: no grid_action adds one (the Add row button needs a click)");
    Ok(())
}

fn follow(ctx: &mut Ctx) -> Step {
    let child = table_name(ctx, "child");
    let parent = table_name(ctx, "rows");
    let query = open_table(ctx, &child, 1)?;
    ctx.step("put the keyboard on the key's cell")?;
    keyboard_in_grid(ctx, &query, 1)?;
    ctx.call("grid_action", json!({ "query": query, "action": "edit_done" }))?;
    ctx.step("follow the foreign key")?;
    let ends = |v: &Value, name: &str| v["table"].as_str().is_some_and(|t| t.ends_with(name));
    let started = Instant::now();
    // The keys may still be read: asked again until it goes.
    let read = loop {
        ctx.call("dispatch_action", json!({ "name": "jnana::FollowForeignKey" }))?;
        let read = ctx.call("query_read", json!({ "query": query }))?;
        if ends(&read, &parent) && read["running"] == false && read["grid"]["row_count"] == 1 {
            break read;
        }
        if started.elapsed() > Duration::from_secs(20) {
            return Err(failed("the parent row", format!("table {}, rows {}", read["table"], read["grid"]["row_count"])));
        }
        std::thread::sleep(Duration::from_millis(200));
    };
    expect(read["grid"]["rows"][0]["cells"][0] == "7", "parent 7", &read["grid"]["rows"])?;
    ctx.step("go back")?;
    ctx.call("dispatch_action", json!({ "name": "jnana::NavigateBack" }))?;
    ctx.wait("the child table again", "query_read", json!({ "query": query }), |v| ends(v, &child))?;
    Ok(())
}

fn details(ctx: &mut Ctx) -> Step {
    let table = table_name(ctx, "rows");
    open_table(ctx, &table, crate::dialect::ROWS)?;
    ctx.step("open Table details")?;
    let read = ctx.call("inspector_read", json!({}))?;
    if read["visible"] != true {
        ctx.call("dispatch_action", json!({ "name": "jnana::ToggleDetails" }))?;
    }
    let shown = ctx.wait("the table's two columns", "inspector_read", json!({}), |v| {
        v["object"]["name"] == table.as_str() && v["details"]["columns"].as_array().is_some_and(|c| c.len() == 2)
    })?;
    let names = shown["details"]["columns"].to_string().to_lowercase();
    expect(names.contains("\"id\"") && names.contains("\"name\""), "id and name", names)?;
    ctx.picture("details");
    ctx.call("dispatch_action", json!({ "name": "jnana::ToggleDetails" }))?;
    Ok(())
}

fn schema(ctx: &mut Ctx) -> Step {
    let table = table_name(ctx, "edit");
    open_table(ctx, &table, 4).or_else(|_| open_table(ctx, &table, 5))?;
    ctx.step("open Edit schema from the palette")?;
    let command = format!("Edit schema of {table}");
    ctx.call("palette_open", json!({ "scope": "Actions", "query": command }))?;
    ctx.call("palette_pick", json!({ "label": command }))?;
    ctx.wait("an Edit schema tab", "app_state", json!({}), |v| v["open"].to_string().contains("edit_schema"))?;
    ctx.gap("Edit schema: no tool drafts or applies a change (add, change and drop a column, a key, an index)");
    Err(Stop::NotPossible("the tab opens; drafting and applying need an edit_schema tool".into()))
}
