//! Headless UI integration tests for 14l, tabs come back with their
//! connection: closing a connection remembers its tabs (in order, with the
//! one in front), and opening it again brings them back held, as launch
//! restore does. Untitled text comes back from a draft, an agent terminal
//! keeps who last worked in it, and Preferences › General › Reopen a
//! connection's tabs off opens it with only what was typed.
//! No display and no database: see `common` for the fixtures.
//!
//! Run: `cargo test -p jnana --test app reopen_tabs::`.

use crate::common::*;
use gpui_kit::{Entity, TestAppContext};
#[allow(unused_imports)]
use gpui_kit::test::{TestQueryExt as _, TestWindowExt as _};
use jnana_query::QueryTab;
use jnana_terminal::{LastAgent, TerminalTab};
use jnana_ui::AppPrefs;
use uuid::Uuid;

const DRAFT: &str = "SELECT 'kept while closed';";

fn close(ui: &Ui, cx: &mut TestAppContext, id: Uuid) {
    ui.act(cx, |window, cx| ui.workspace.update(cx, |ws, cx| ws.request_close_connection(id, window, cx)));
    ui.confirm_close(cx);
    cx.run_until_parked();
}

fn reopen(ui: &Ui, cx: &mut TestAppContext, id: Uuid) {
    ui.act(cx, |window, cx| ui.workspace.update(cx, |ws, cx| ws.open_connection(id, window, cx)));
    cx.run_until_parked();
}

fn is_open(ui: &Ui, cx: &mut TestAppContext, id: Uuid) -> bool {
    ui.workspace.read_with(cx, |ws, _| ws.open_connections().contains(&id))
}

fn remembers(ui: &Ui, cx: &mut TestAppContext, id: Uuid) -> bool {
    ui.workspace.read_with(cx, |ws, _| ws.remembers_tabs_of(id))
}

fn terminals(ui: &Ui, cx: &mut TestAppContext) -> Vec<Entity<TerminalTab>> {
    ui.workspace.read_with(cx, |ws, _| ws.terminal_tabs())
}

/// What each query tab is, in strip order: "table <name>",
/// "untitled <text>" or "file".
fn kinds(ui: &Ui, cx: &mut TestAppContext) -> Vec<String> {
    let tabs = ui.tabs(cx);
    tabs.iter()
        .map(|t| {
            t.read_with(cx, |q: &QueryTab, cx| {
                if let Some(target) = q.table_target() {
                    format!("table {}", target.name())
                } else if q.file_path().is_none() {
                    format!("untitled {}", q.sql(cx))
                } else {
                    "file".to_string()
                }
            })
        })
        .collect()
}

/// The test connection with one tab of each kind: a table tab, an untitled
/// tab with text and a terminal an agent worked in, with the table tab in
/// front.
fn every_kind(ui: &Ui, cx: &mut TestAppContext) -> Entity<QueryTab> {
    let id = profile().id;
    // The blank tab the connection opened with.
    ui.press(cx, "secondary-w");
    let table = ui.open_table(cx, "public", "orders");
    ui.act(cx, |window, cx| ui.workspace.update(cx, |ws, cx| ws.open_sql_tab(id, DRAFT.into(), window, cx)));
    ui.press(cx, "ctrl-`");
    let terminal = ui.workspace.read_with(cx, |ws, _| ws.front_terminal()).expect("⌃` opens a terminal");
    let agent = LastAgent { name: "Claude Code".into(), session: Some("s-14l".into()), display: Some("Qa21Bot".into()) };
    ui.act(cx, |_, cx| terminal.update(cx, |t, cx| t.set_last_agent(Some(agent), cx)));
    // The table tab back in front.
    ui.act(cx, |window, cx| {
        ui.workspace.update(cx, |ws, cx| ws.open_table_tab(id, "public".into(), "orders".into(), window, cx))
    });
    assert_eq!(ui.front(cx), table);
    table
}

#[gpui_kit::test]
fn closing_and_reopening_brings_back_every_tab_in_order_with_the_front_one_in_front(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let id = profile().id;
    every_kind(&ui, cx);
    let before = kinds(&ui, cx);
    assert_eq!(before, vec!["table orders".to_string(), format!("untitled {DRAFT}")]);

    close(&ui, cx, id);
    assert!(!is_open(&ui, cx, id), "closed");
    assert!(remembers(&ui, cx, id), "its tabs are remembered");
    assert!(terminals(&ui, cx).is_empty());

    reopen(&ui, cx, id);
    assert!(!remembers(&ui, cx, id), "brought back once");
    assert_eq!(kinds(&ui, cx), before, "the same query tabs, in the same order");
    let front = ui.front(cx);
    assert_eq!(front.read_with(cx, |q, _| q.table_target().map(|t| t.name().to_string())), Some("orders".into()), "the front tab in front");
    assert_eq!(terminals(&ui, cx).len(), 1, "its terminal");
}

#[gpui_kit::test]
fn a_terminal_in_front_comes_back_in_front(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let id = profile().id;
    ui.press(cx, "ctrl-`");
    assert!(ui.workspace.read_with(cx, |ws, _| ws.front_terminal()).is_some());
    close(&ui, cx, id);
    reopen(&ui, cx, id);
    let terminals = terminals(&ui, cx);
    assert_eq!(terminals.len(), 1);
    assert_eq!(ui.workspace.read_with(cx, |ws, _| ws.front_terminal()), Some(terminals[0].clone()), "in front again");
}

#[gpui_kit::test]
fn untitled_text_comes_back(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let id = profile().id;
    // Its own text: tests running beside it share the drafts folder.
    let text = format!("SELECT 'untitled {}';", Uuid::new_v4().simple());
    ui.act(cx, |window, cx| ui.workspace.update(cx, |ws, cx| ws.open_sql_tab(id, text.clone(), window, cx)));
    close(&ui, cx, id);
    reopen(&ui, cx, id);
    let untitled: Vec<String> = kinds(&ui, cx).into_iter().filter(|k| k.starts_with("untitled")).collect();
    assert_eq!(untitled, vec![format!("untitled {text}")], "in an untitled tab, not a file");
    // The draft stays until something newer replaces it: a crash now still
    // brings the text back.
    let drafts = ui.workspace.read_with(cx, |_, cx| jnana::restore::drafts::dir(id, cx));
    let left = std::fs::read_dir(&drafts)
        .map(|d| d.flatten().filter(|f| std::fs::read_to_string(f.path()).is_ok_and(|t| t == text)).count())
        .unwrap_or(0);
    assert_eq!(left, 1, "one draft in {}", drafts.display());
}

#[gpui_kit::test]
fn an_agent_terminal_keeps_who_last_worked_in_it(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let id = profile().id;
    every_kind(&ui, cx);
    close(&ui, cx, id);
    reopen(&ui, cx, id);
    let terminal = terminals(&ui, cx).into_iter().next().expect("the terminal is back");
    let last = terminal.read_with(cx, |t, _| t.last_agent());
    assert_eq!(last, Some(LastAgent { name: "Claude Code".into(), session: Some("s-14l".into()), display: Some("Qa21Bot".into()) }), "with its registered name (Run 6)");
}

#[gpui_kit::test]
fn with_the_preference_off_only_what_was_typed_comes_back(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let id = profile().id;
    cx.update(|cx| AppPrefs::update(cx, |p| p.reopen_tabs = false));
    every_kind(&ui, cx);
    close(&ui, cx, id);
    reopen(&ui, cx, id);
    assert_eq!(kinds(&ui, cx), vec![format!("untitled {DRAFT}")], "the untitled text, no table");
    assert!(terminals(&ui, cx).is_empty(), "nothing was typed at its prompt");
    cx.update(|cx| AppPrefs::update(cx, |p| p.reopen_tabs = true));
}

#[gpui_kit::test]
fn turning_the_preference_off_forgets_what_was_remembered(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let id = profile().id;
    every_kind(&ui, cx);
    close(&ui, cx, id);
    assert!(remembers(&ui, cx, id));
    cx.update(|cx| AppPrefs::update(cx, |p| p.reopen_tabs = false));
    reopen(&ui, cx, id);
    assert!(!remembers(&ui, cx, id), "let go");
    assert_eq!(kinds(&ui, cx), vec![format!("untitled {DRAFT}")]);
    cx.update(|cx| AppPrefs::update(cx, |p| p.reopen_tabs = true));
}

#[gpui_kit::test]
fn a_filtered_and_sorted_table_tab_comes_back_the_same(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let id = profile().id;
    let table = ui.open_table(cx, "public", "orders");
    let state = jnana_query::TableState::from_line("limit=50\tany=0\tview=pills\tsort=created_at|desc\tfilter=status|text|eq|paid|");
    assert!(!state.is_default() && state.filters.len() == 1 && state.sorts.len() == 1, "{state:?}");
    let set = state.clone();
    ui.act(cx, |window, cx| table.update(cx, |t, cx| t.set_table_state(set, window, cx)));
    assert_eq!(table.read_with(cx, |t, cx| t.table_state(cx)), Some(state.clone()), "set as asked");
    close(&ui, cx, id);
    reopen(&ui, cx, id);
    let back = ui.tabs(cx).into_iter().find(|t| t.read_with(cx, |q, _| q.table_target().is_some())).expect("the table tab is back");
    assert_eq!(back.read_with(cx, |t, cx| t.table_state(cx)), Some(state), "same filters, sort and limit");
}

#[gpui_kit::test]
fn quitting_keeps_untitled_text_of_open_connections_as_drafts(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let id = profile().id;
    let text = format!("SELECT 'open at quit {}';", Uuid::new_v4().simple());
    ui.act(cx, |window, cx| ui.workspace.update(cx, |ws, cx| ws.open_sql_tab(id, text.clone(), window, cx)));
    let read_drafts = |ui: &Ui, cx: &mut TestAppContext| -> Vec<(std::path::PathBuf, String)> {
        let dir = ui.workspace.read_with(cx, |_, cx| jnana::restore::drafts::dir(id, cx));
        std::fs::read_dir(&dir)
            .map(|d| d.flatten().map(|f| f.path()).filter_map(|p| std::fs::read_to_string(&p).ok().map(|t| (p, t))).collect())
            .unwrap_or_default()
    };
    ui.act(cx, |_, cx| _ = ui.workspace.update(cx, |ws, cx| ws.keep_drafts_for_leaving(cx)));
    let first: Vec<_> = read_drafts(&ui, cx).into_iter().filter(|(_, t)| *t == text).collect();
    assert_eq!(first.len(), 1, "written once");
    // A quit that was cancelled, then another: the draft is replaced, not doubled.
    ui.act(cx, |_, cx| _ = ui.workspace.update(cx, |ws, cx| ws.keep_drafts_for_leaving(cx)));
    let second: Vec<_> = read_drafts(&ui, cx).into_iter().filter(|(_, t)| *t == text).collect();
    assert_eq!(second.len(), 1, "one draft per tab");
    assert!(!first[0].0.exists() || first[0].0 == second[0].0, "the first one is gone");
    // Closing the connection writes its own draft; the quit one goes.
    close(&ui, cx, id);
    let after: Vec<_> = read_drafts(&ui, cx).into_iter().filter(|(_, t)| *t == text).collect();
    assert_eq!(after.len(), 1, "only the close's draft");
    reopen(&ui, cx, id);
    assert_eq!(read_drafts(&ui, cx).into_iter().filter(|(_, t)| *t == text).count(), 1, "kept until something replaces it");
}

#[gpui_kit::test]
fn resuming_re_tags_a_reopened_agent_terminal_as_the_agent_s(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let id = profile().id;
    // Its access (the same everywhere: reads run, writes ask) comes back
    // with the terminal.
    every_kind(&ui, cx);
    let terminal = terminals(&ui, cx).into_iter().next().unwrap();
    let token = "as_resumetest0000000000000000";
    ui.act(cx, |_, cx| {
        terminal.update(cx, |t, cx| t.set_last_agent(Some(LastAgent { name: "Claude Code".into(), session: Some(token.into()), display: None }), cx))
    });
    close(&ui, cx, id);
    reopen(&ui, cx, id);
    let back = terminals(&ui, cx).into_iter().next().expect("the terminal is back");
    assert!(back.read_with(cx, |t, _| t.agent().is_none()), "the user's terminal until the agent returns");
    assert_eq!(back.read_with(cx, |t, _| t.last_agent().and_then(|a| a.session)).as_deref(), Some(token), "it remembers the session");
    ui.act(cx, |_, cx| jnana::agents::retag(&back, "Claude Code", token, cx));
    back.read_with(cx, |t, _| {
        assert_eq!(t.agent().map(|a| a.name.to_string()).as_deref(), Some("Claude Code"), "the agent's again");
        assert!(t.agent().is_some_and(|a| !a.read_only && a.ask_writes), "with its access there");
        assert_eq!(t.last_agent(), Some(LastAgent { name: "Claude Code".into(), session: Some(token.into()), display: None }));
    });
}

/// 14j acceptance: a terminal whose transaction was open when Jnana quit
/// comes back saying the quit rolled it back, with its writes, and the
/// resume answer reads it from there (`transaction_lost`, the note). The
/// session file a quit writes is stood in for by `remember` (headless tests
/// write none).
#[gpui_kit::test]
fn a_transaction_open_at_quit_comes_back_rolled_back(cx: &mut TestAppContext) {
    use jnana::restore::{Ended, Remembered, SavedConnection, SavedTab};
    use jnana_terminal::RolledBackWhen;

    let ui = boot(cx);
    let id = profile().id;
    close(&ui, cx, id);
    let terminal = Uuid::new_v4();
    let agent = LastAgent { name: "Claude Code".into(), session: Some("s-quit".into()), display: None };
    ui.act(cx, |_, cx| {
        ui.workspace.update(cx, |ws, _| {
            ws.remember(Remembered {
                saved: SavedConnection { id, tabs: vec![SavedTab::Terminal { id: terminal, last_agent: Some(agent.clone()), open_writes: Some(1) }] },
                front: Some(0),
                ended: Ended::Quit,
            })
        })
    });
    reopen(&ui, cx, id);
    let tab = terminals(&ui, cx).into_iter().find(|t| t.read_with(cx, |t, _| t.id() == terminal)).expect("the terminal came back");
    tab.read_with(cx, |t, _| {
        assert_eq!(t.rolled_back(), Some((RolledBackWhen::JnanaQuit, 1)), "the quit rolled back 1 write");
        assert_eq!(t.last_agent(), Some(agent.clone()));
    });
}

/// Any quit (also one that skips the Quit action, like AppleScript's) writes
/// the session first and nothing after, so the teardown's rollbacks can't
/// overwrite the open writes it saved.
#[gpui_kit::test]
fn a_quit_writes_the_session_once_and_then_nothing(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let id = profile().id;
    ui.press(cx, "ctrl-`");
    let saved = ui.workspace.read_with(cx, |ws, cx| ws.saved_tabs_of(id, cx)).expect("open");
    assert!(saved.tabs.iter().any(|t| matches!(t, jnana::restore::SavedTab::Terminal { .. })), "its terminal is saved");
    assert!(!ui.workspace.read_with(cx, |ws, _| ws.is_leaving()));
    cx.quit();
    assert!(ui.workspace.read_with(cx, |ws, _| ws.is_leaving()), "the quit observer ran");
}

/// Follows a key from the front table tab to customers (phase 33).
fn follow_to_customers(ui: &Ui, cx: &mut TestAppContext, tab: &Entity<QueryTab>) {
    let target = jnana_query::TableTarget::new("public", "customers");
    let filter = jnana_db::sql::Filter::new("id", "int4", jnana_db::sql::FilterOp::Eq, "1");
    ui.act(cx, |window, cx| tab.update(cx, |t, cx| t.follow_to(target, vec![filter], "id = 1", window, cx)));
}

fn on_show(tab: &Entity<QueryTab>, cx: &mut TestAppContext) -> (Option<String>, String) {
    tab.read_with(cx, |t, _| (t.table_target().map(|t| t.name().to_string()), t.title().to_string()))
}

/// A followed key shows another table: the tab's name says that one.
#[gpui_kit::test]
fn a_followed_tab_s_name_says_the_table_on_show(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let orders = ui.open_table(cx, "public", "orders");
    follow_to_customers(&ui, cx, &orders);
    ui.look(cx, |w, _| assert!(has_visible_label(w, "orders \u{203a} customers, customers in public")));
}

#[gpui_kit::test]
fn choosing_the_home_table_returns_to_the_start_of_its_trail(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let orders = ui.open_table(cx, "public", "orders");
    follow_to_customers(&ui, cx, &orders);
    assert_eq!(on_show(&orders, cx), (Some("customers".into()), "orders › customers".into()));
    assert_eq!(ui.revealed(cx), Some(("public".into(), "customers".into())), "the sidebar points at the table shown");

    let chosen = ui.open_table(cx, "public", "orders");
    assert_eq!(chosen, orders, "still the orders tab");
    assert_eq!(on_show(&orders, cx), (Some("orders".into()), "orders".into()));
    assert_eq!(orders.read_with(cx, |t, _| t.stops().len()), 2, "the way forward is kept");

    // The table followed to gets a tab of its own.
    assert_ne!(ui.open_table(cx, "public", "customers"), orders);
}

#[gpui_kit::test]
fn a_followed_tab_comes_back_on_its_home_table(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let id = profile().id;
    let orders = ui.open_table(cx, "public", "orders");
    follow_to_customers(&ui, cx, &orders);
    close(&ui, cx, id);
    reopen(&ui, cx, id);
    assert!(kinds(&ui, cx).contains(&"table orders".to_string()));
    let back = ui.tabs(cx).into_iter().find(|t| t.read_with(cx, |q, _| q.table_target().is_some())).expect("the table tab is back");
    assert_eq!(on_show(&back, cx), (Some("orders".into()), "orders".into()));
    assert_eq!(back.read_with(cx, |t, cx| t.table_state(cx)).map(|s| s.filters.len()), Some(0), "not the followed table's filter");

    // The same for a closed tab reopened.
    let tab = ui.open_table(cx, "public", "orders");
    follow_to_customers(&ui, cx, &tab);
    ui.press(cx, "secondary-w");
    ui.press(cx, "secondary-shift-t");
    assert_eq!(on_show(&ui.front(cx), cx), (Some("orders".into()), "orders".into()));
}
