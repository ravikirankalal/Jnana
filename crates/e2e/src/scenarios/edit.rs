//! Changing data and structure: cells, rows, commit and roll back, a foreign
//! key there and back, Table details, Edit schema.
//!
//! Not here: waits and failures (`ctx.rs`), an engine's SQL (`dialect.rs`).

use std::time::{Duration, Instant};

use serde_json::{Value, json};

use super::{Scenario, editable, open_table, scenario, table_name};
use crate::ctx::{Ctx, Step, expect, failed};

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
    editable(ctx, query)?;
    ctx.call("dispatch_action",json!({ "name": "jnana::ToggleEditMode" }))?;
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
    editable(ctx, &query)?;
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
    ctx.step("add a row and commit")?;
    ctx.call("grid_action", json!({ "query": query, "action": "edit_on" }))?;
    let added = ctx.call("grid_action", json!({ "query": query, "action": "add_row" }))?;
    // A deleted row is shown until Done: the new one is the last.
    let last = added["grid"]["row_count"].as_u64().unwrap_or(5).saturating_sub(1);
    // Its first cell opens for typing: closed, then filled.
    ctx.call("press", json!({ "keys": "escape" }))?;
    ctx.call("grid_action", json!({ "query": query, "action": "edit_set", "row": last, "column": 0, "value": "9" }))?;
    ctx.call("grid_action", json!({ "query": query, "action": "edit_set", "row": last, "column": 1, "value": "added" }))?;
    ctx.call("grid_action", json!({ "query": query, "action": "edit_commit" }))?;
    server_says(ctx, &count, "5")?;
    server_says(ctx, &format!("SELECT name FROM {table} WHERE id = 9"), "added")?;
    ctx.call("grid_action", json!({ "query": query, "action": "edit_done" }))?;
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
    // The keys may still be read: asked again until it goes, and never on the
    // parent, where the key opens the menu of what points here.
    let read = loop {
        let mut read = ctx.call("query_read", json!({ "query": query }))?;
        if !ends(&read, &parent) {
            ctx.call("dispatch_action", json!({ "name": "jnana::FollowForeignKey" }))?;
            read = ctx.call("query_read", json!({ "query": query }))?;
        }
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
    open_table(ctx, &table, 5).or_else(|_| open_table(ctx, &table, 4))?;
    ctx.step("open Edit schema from the palette")?;
    let command = format!("Edit schema of {table}");
    ctx.call("palette_open", json!({ "scope": "Actions", "query": command }))?;
    ctx.call("palette_pick", json!({ "label": command }))?;
    ctx.wait("an Edit schema tab", "app_state", json!({}), |v| v["open"].to_string().contains("edit_schema"))?;
    // Oracle folds an unquoted name to capitals.
    let upper = ctx.dialect.engine == jnana_db::Engine::Oracle;
    let word = |name: &str| if upper { name.to_uppercase() } else { name.to_string() };
    let (note, remark, index, check) = (word("note"), word("remark"), word("jnana_e2e_ix"), word("jnana_e2e_ck"));
    let count_of = |column: &str| format!("SELECT COUNT({column}) FROM {table}");

    ctx.step("add a column")?;
    drafted(ctx, json!({ "action": "add_column", "name": note, "type": "varchar(40)" }))?;
    applied(ctx)?;
    server_says(ctx, &count_of(&note), "0")?;
    ctx.step("rename it and widen it")?;
    drafted(ctx, json!({ "action": "change_column", "column": note, "name": remark, "type": "varchar(80)" }))?;
    applied(ctx)?;
    server_says(ctx, &count_of(&remark), "0")?;
    ctx.step("add an index and a check")?;
    drafted(ctx, json!({ "action": "add_index", "name": index, "columns": [remark] }))?;
    drafted(ctx, json!({ "action": "add_key", "kind": "check", "name": check, "condition": "id > 0" }))?;
    applied(ctx)?;
    let refused = ctx.side.execute(&format!("INSERT INTO {table} (id, name) VALUES (-1, 'no')")).is_err();
    expect(refused, "the check refusing id -1", "the row went in")?;
    ctx.step("drop the index")?;
    drafted(ctx, json!({ "action": "drop_key", "name": index }))?;
    applied(ctx)?;
    ctx.step("drop the column")?;
    drafted(ctx, json!({ "action": "drop_column", "column": remark }))?;
    let state = applied(ctx)?;
    if state["question"].is_null() {
        let gone = ctx.side.value(&count_of(&remark)).is_err();
        expect(gone, "the column gone", "it is still there")?;
    } else {
        // Dropping deletes values: asked, and the driver never answers.
        server_says(ctx, &count_of(&remark), "0")?;
        ctx.gap("Edit schema: the question before a column is dropped is answered by a click only");
    }
    // Nothing is left to be asked about at a close or a quit.
    ctx.call("edit_schema", json!({ "action": "discard" }))?;
    Ok(())
}

/// One change to the draft, waiting while the table is still being read.
fn drafted(ctx: &mut Ctx, args: Value) -> Step<Value> {
    let started = Instant::now();
    loop {
        match ctx.try_call("edit_schema", args.clone())? {
            Ok(state) => {
                expect(state["changes"].as_u64().unwrap_or(0) > 0, "a change in the draft", &state)?;
                return Ok(state);
            }
            Err(why) if started.elapsed() > Duration::from_secs(20) => return Err(failed("a draft that takes changes", why)),
            Err(_) => std::thread::sleep(Duration::from_millis(200)),
        }
    }
}

/// ⌘↵ until the statements are sent (the first press may only show them), then
/// the table read again; or the question it asked, left open.
fn applied(ctx: &mut Ctx) -> Step<Value> {
    let started = Instant::now();
    loop {
        let state = ctx.call("edit_schema", json!({ "action": "apply" }))?;
        if !state["question"].is_null() {
            return Ok(state);
        }
        if state["changes"] == 0 && state["applying"] == false {
            return Ok(state);
        }
        if started.elapsed() > Duration::from_secs(30) {
            return Err(failed("the changes applied", state.to_string()));
        }
        std::thread::sleep(Duration::from_millis(300));
    }
}
