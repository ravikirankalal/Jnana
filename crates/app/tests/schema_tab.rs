//! Headless UI tests of the schema tab in the window (phase 34): each way in
//! opens the one tab of a table, it cannot be renamed, ⌘⇧T and session.txt
//! bring it back, and an agent sees it and is refused.
//! What the tab shows is tested in `jnana-schema`; the Database panel's menu
//! in `jnana-explorer` (the headless suite has no schema tree).
//! No display and no database: see `common` for the fixtures.
//!
//! Run: `cargo test -p jnana --test app schema_tab::`.

use std::rc::Rc;

use crate::common::*;
use gpui_kit::{EntityId, TestAppContext};
#[allow(unused_imports)]
use gpui_kit::test::{TestQueryExt as _, TestWindowExt as _};
use jnana::ShellCommand;
use jnana::restore::{SavedTab, SessionFile};
use jnana_ui::intent::Intent;
use serde_json::{Value, json};

fn run(ui: &Ui, cx: &mut TestAppContext, command: ShellCommand) {
    ui.act(cx, |window, cx| ui.workspace.update(cx, |ws, cx| ws.run_command(command, window, cx)));
}

/// What "Open schema" in the Database panel and the palette's table row send.
fn open_schema(ui: &Ui, cx: &mut TestAppContext, name: &str) {
    let intent = Intent::OpenSchema { connection: profile().id, schema: "public".into(), name: name.to_string().into() };
    ui.act(cx, |window, cx| ui.workspace.update(cx, |ws, cx| ws.handle_intent(&intent, window, cx)));
}

/// The schema tabs, by their table.
fn schemas(ui: &Ui, cx: &mut TestAppContext) -> Vec<String> {
    ui.workspace.read_with(cx, |ws, cx| ws.schema_tabs().iter().map(|t| t.read(cx).title().to_string()).collect())
}

fn front_schema(ui: &Ui, cx: &mut TestAppContext) -> Option<String> {
    ui.workspace.read_with(cx, |ws, cx| ws.front_schema().map(|t| t.read(cx).full_title().to_string()))
}

fn schema_id(ui: &Ui, cx: &mut TestAppContext) -> EntityId {
    ui.workspace.read_with(cx, |ws, _| ws.front_schema().expect("a schema tab in front").entity_id())
}

#[gpui_kit::test]
fn every_way_in_opens_the_one_tab_of_a_table(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let orders = ui.open_table(cx, "public", "orders");

    // The table tab's "Show schema".
    ui.click(cx, "show-schema");
    assert_eq!(front_schema(&ui, cx).as_deref(), Some("orders, schema"));
    let first = schema_id(&ui, cx);
    assert!(ui.workspace.read_with(cx, |ws, _| ws.front_query()).is_none(), "no query tab is in front behind it");
    assert!(ui.look(cx, |w, _| has_visible_label(w, "orders, rows")), "the table tab says which it is");

    // Again, from the Database panel and from the palette: the same tab.
    ui.act(cx, |window, cx| ui.workspace.update(cx, |ws, cx| ws.open_table_tab(profile().id, "public".into(), "orders".into(), window, cx)));
    assert_eq!(front_schema(&ui, cx), None, "the rows are their own tab");
    open_schema(&ui, cx, "orders");
    assert_eq!(schema_id(&ui, cx), first);
    ui.act(cx, |window, cx| ui.workspace.update(cx, |ws, cx| ws.open_table_tab(profile().id, "public".into(), "orders".into(), window, cx)));
    ui.press(cx, "secondary-k");
    ui.type_text(cx, ">schema of orders");
    ui.press(cx, "enter");
    assert_eq!(schema_id(&ui, cx), first);
    assert_eq!(schemas(&ui, cx), ["orders"]);
    assert!(ui.tabs(cx).contains(&orders));

    // Another table gets its own.
    open_schema(&ui, cx, "customers");
    assert_eq!(schemas(&ui, cx), ["orders", "customers"]);
}

#[gpui_kit::test]
fn it_cannot_be_renamed_and_closes_and_reopens_where_it_was(cx: &mut TestAppContext) {
    let ui = boot(cx);
    open_schema(&ui, cx, "orders");
    ui.act(cx, |window, cx| ui.workspace.update(cx, |ws, cx| ws.open_sql_tab(profile().id, "SELECT 1;".into(), window, cx)));
    let after = ui.workspace.read_with(cx, |ws, _| ws.bar_order_ids());
    open_schema(&ui, cx, "orders");

    // F2 does nothing: no dialog opens.
    ui.press(cx, "f2");
    ui.look(cx, |window, cx| assert!(!gpui_kit::component::WindowExt::has_active_dialog(window, cx)));
    ui.press(cx, "secondary-w");
    assert!(schemas(&ui, cx).is_empty());
    ui.press(cx, "secondary-shift-t");
    assert_eq!(front_schema(&ui, cx).as_deref(), Some("orders, schema"));
    let now = ui.workspace.read_with(cx, |ws, _| ws.bar_order_ids());
    assert_eq!(now.len(), after.len());
    assert_eq!(now.first(), Some(&schema_id(&ui, cx)), "in its old place, not last");
}

#[gpui_kit::test]
fn closing_the_connection_keeps_it_and_opening_brings_it_back(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let id = profile().id;
    open_schema(&ui, cx, "orders");
    ui.act(cx, |window, cx| ui.workspace.update(cx, |ws, cx| ws.request_close_connection(id, window, cx)));
    assert!(schemas(&ui, cx).is_empty(), "closed at once: it holds nothing to ask about");
    ui.act(cx, |window, cx| ui.workspace.update(cx, |ws, cx| ws.open_connection(id, window, cx)));
    assert_eq!(schemas(&ui, cx), ["orders"]);
    assert_eq!(front_schema(&ui, cx).as_deref(), Some("orders, schema"));
}

/// session.txt: the schema tab's line, a damaged one costing only itself. A
/// Jnana without the kind skips the line, as any line it doesn't know.
#[test]
fn session_txt_keeps_it_and_a_damaged_line_loses_only_itself() {
    let id = uuid::Uuid::new_v4();
    let text = format!("connection {id}\nschema {id} public\torders\nschema {id} damaged\nschema {id} \torders\ntable {id} public\torders\n");
    let file = SessionFile::parse(&text);
    let tabs = &file.session.connections[0].tabs;
    let schema = SavedTab::Schema { schema: "public".into(), name: "orders".into() };
    assert_eq!(tabs, &[schema, SavedTab::Table { schema: "public".into(), name: "orders".into(), state: None }]);
    assert_eq!(SessionFile::parse(&file.to_text()), file);
}

/// An agent's call, answered or refused.
fn tool(ui: &Ui, cx: &mut TestAppContext, name: &str, args: Value) -> Value {
    let (window, workspace) = (ui.window, ui.workspace.clone());
    let task = cx.update(|cx| jnana::agents::call_tool_for_test(window, workspace, name, args, cx));
    let done: Rc<std::cell::RefCell<Option<Value>>> = Rc::default();
    let out = done.clone();
    cx.update(|cx| {
        cx.spawn(async move |_| {
            let answer = task.await.unwrap_or_else(|refused| refused);
            *out.borrow_mut() = Some(answer);
        })
        .detach()
    });
    for _ in 0..600 {
        cx.run_until_parked();
        if let Some(answer) = done.borrow_mut().take() {
            return answer;
        }
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    panic!("{name} never answered");
}

#[gpui_kit::test]
fn an_agent_sees_it_and_is_told_to_use_the_table_tab(cx: &mut TestAppContext) {
    let ui = boot(cx);
    cx.update(|cx| {
        jnana::agents::hold_for_test("Claude Code", profile().id, cx);
        jnana::agents::connect_for_test("Claude Code", cx);
    });
    open_schema(&ui, cx, "orders");

    let listed = tool(&ui, cx, "list_tabs", json!({}));
    let files = listed["files"].as_array().unwrap_or_else(|| panic!("{listed}"));
    let entry = files.iter().find(|f| f["kind"] == "schema").unwrap_or_else(|| panic!("{listed}"));
    assert_eq!((entry["table"].as_str(), entry["title"].as_str()), (Some("public.orders"), Some("orders, schema")), "{entry}");
    for absent in ["transaction", "running", "tab_state", "path"] {
        assert!(entry.get(absent).is_none(), "{entry}");
    }

    let handle = entry["handle"].clone();
    for (name, args) in [
        ("read_file", json!({ "file": handle })),
        ("table_read", json!({ "file": "orders" })),
        ("table_query", json!({ "file": "orders, schema", "reason": "Look" })),
        ("read_terminal", json!({ "terminal": entry["id"] })),
    ] {
        let out = tool(&ui, cx, name, args);
        let said = out.to_string();
        assert!(said.contains("bad_args") && said.contains("schema tab of public.orders"), "{name}: {said}");
        assert!(said.contains("open_table") && said.contains("relations"), "{name}: {said}");
    }
    assert_eq!(front_schema(&ui, cx).as_deref(), Some("orders, schema"), "nothing moved");
}

#[gpui_kit::test]
fn it_steps_with_the_tabs(cx: &mut TestAppContext) {
    let ui = boot(cx);
    open_schema(&ui, cx, "orders");
    let id = schema_id(&ui, cx);
    run(&ui, cx, ShellCommand::PrevQueryTab);
    assert_eq!(front_schema(&ui, cx), None);
    run(&ui, cx, ShellCommand::NextQueryTab);
    assert_eq!(schema_id(&ui, cx), id);
    ui.press(cx, "secondary-[");
    assert_eq!(front_schema(&ui, cx), None);
    ui.press(cx, "secondary-]");
    assert_eq!(schema_id(&ui, cx), id);
}
