//! Headless UI tests of the bar's one order (the user, 16 Dec: "the
//! terminal tabs are sticking to the right. Make them behave like regular
//! tabs"): after the pinned scratch tab, query and terminal tabs
//! sit in the order they opened; ⌘⇧[ ⌘⇧] and closes follow that order;
//! the scratch tab stays first and never closes.
//!
//! Run: `cargo test -p jnana --test app tab_order::`.

use crate::common::*;
use gpui_kit::{EntityId, TestAppContext};
#[allow(unused_imports)]
use gpui_kit::test::{TestQueryExt as _, TestWindowExt as _};
use jnana::workspace::ShellCommand;

fn order(ui: &Ui, cx: &mut TestAppContext) -> Vec<EntityId> {
    ui.workspace.read_with(cx, |ws, _| ws.bar_order_ids())
}

/// The tab in front: a terminal or a query tab.
fn front(ui: &Ui, cx: &mut TestAppContext) -> Option<EntityId> {
    ui.workspace.read_with(cx, |ws, _| ws.front_terminal().map(|t| t.entity_id()).or_else(|| ws.front_query().map(|q| q.entity_id())))
}

fn run(ui: &Ui, cx: &mut TestAppContext, command: ShellCommand) {
    ui.act(cx, |window, cx| ui.workspace.update(cx, |ws, cx| ws.run_command(command, window, cx)));
}

fn scratch(ui: &Ui, cx: &mut TestAppContext) -> EntityId {
    let id = profile().id;
    ui.workspace.read_with(cx, |ws, _| ws.query_tabs().into_iter().find(|t| ws.is_scratch_tab(t)).map(|t| t.entity_id())).unwrap_or_else(|| panic!("{id}: a scratch tab"))
}

/// A query tab, a terminal, a query tab: the bar in that order.
fn query_terminal_query(ui: &Ui, cx: &mut TestAppContext) -> (EntityId, EntityId, EntityId) {
    let id = profile().id;
    ui.act(cx, |window, cx| ui.workspace.update(cx, |ws, cx| ws.open_sql_tab(id, "SELECT 'first';".into(), window, cx)));
    let q1 = ui.front(cx).entity_id();
    ui.press(cx, "ctrl-`");
    let t = ui.workspace.read_with(cx, |ws, _| ws.front_terminal()).expect("⌃` opens a terminal").entity_id();
    ui.act(cx, |window, cx| ui.workspace.update(cx, |ws, cx| ws.open_sql_tab(id, "SELECT 'second';".into(), window, cx)));
    let q2 = ui.front(cx).entity_id();
    (q1, t, q2)
}

#[gpui_kit::test]
fn a_terminal_sits_where_it_opened_among_query_tabs(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let (q1, t, q2) = query_terminal_query(&ui, cx);
    assert_eq!(order(&ui, cx), vec![q1, t, q2], "in the order they opened, the terminal not last");
    // The bar draws them so: the terminal left of the second query tab.
    ui.look(cx, |w, _| {
        let terminal = w.find(("close-terminal", t.as_u64())).bounds();
        let second = w.find(("close-tab", q2.as_u64())).bounds();
        assert!(terminal.origin.x < second.origin.x, "terminal {terminal:?} before the second query tab {second:?}");
    });
}

#[gpui_kit::test]
fn next_and_previous_tab_follow_the_bar(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let (q1, t, q2) = query_terminal_query(&ui, cx);
    let s = scratch(&ui, cx);
    assert_eq!(front(&ui, cx), Some(q2));
    // ⌘⇧]: wraps to the scratch tab, then the first query tab, then the
    // terminal.
    run(&ui, cx, ShellCommand::NextQueryTab);
    assert_eq!(front(&ui, cx), Some(s), "wraps to the scratch tab");
    run(&ui, cx, ShellCommand::NextQueryTab);
    assert_eq!(front(&ui, cx), Some(q1));
    run(&ui, cx, ShellCommand::NextQueryTab);
    assert_eq!(front(&ui, cx), Some(t), "the terminal in its place");
    run(&ui, cx, ShellCommand::NextQueryTab);
    assert_eq!(front(&ui, cx), Some(q2));
    // ⌘⇧[ back.
    run(&ui, cx, ShellCommand::PrevQueryTab);
    assert_eq!(front(&ui, cx), Some(t));
    run(&ui, cx, ShellCommand::PrevQueryTab);
    assert_eq!(front(&ui, cx), Some(q1));
}

#[gpui_kit::test]
fn closing_a_middle_terminal_brings_its_right_neighbour_forward(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let (q1, t, q2) = query_terminal_query(&ui, cx);
    // The terminal in front, then ⌘W: nothing open in it, so it closes.
    run(&ui, cx, ShellCommand::PrevQueryTab);
    assert_eq!(front(&ui, cx), Some(t));
    run(&ui, cx, ShellCommand::CloseTab);
    assert_eq!(order(&ui, cx), vec![q1, q2], "the terminal went, the rest kept their order");
    assert_eq!(front(&ui, cx), Some(q2), "its right-hand neighbour comes forward");
    // Closing the last tab brings its left neighbour forward.
    run(&ui, cx, ShellCommand::CloseTab);
    assert_eq!(front(&ui, cx), Some(q1));
}

#[gpui_kit::test]
fn a_tab_opened_after_a_terminal_goes_after_it(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let (_, t, q2) = query_terminal_query(&ui, cx);
    ui.press(cx, "ctrl-`");
    let t2 = ui.workspace.read_with(cx, |ws, _| ws.front_terminal()).expect("a second terminal").entity_id();
    let bar = order(&ui, cx);
    assert_eq!(&bar[1..], &[t, q2, t2], "a new terminal goes last, after the query tab: {bar:?}");
}

#[gpui_kit::test]
fn the_scratch_tab_stays_first_and_never_closes(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let (_, _, _) = query_terminal_query(&ui, cx);
    let s = scratch(&ui, cx);
    assert!(!order(&ui, cx).contains(&s), "pinned before the bar's order");
    run(&ui, cx, ShellCommand::NextQueryTab);
    assert_eq!(front(&ui, cx), Some(s));
    run(&ui, cx, ShellCommand::CloseTab);
    assert_eq!(scratch(&ui, cx), s, "the scratch tab stays");
    assert_eq!(front(&ui, cx), Some(s), "and stays in front");
}

#[gpui_kit::test]
fn reopening_a_connection_keeps_the_mixed_order(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let id = profile().id;
    query_terminal_query(&ui, cx);
    let kinds = |ui: &Ui, cx: &mut TestAppContext| {
        ui.workspace.read_with(cx, |ws, cx| {
            let terminals: Vec<EntityId> = ws.terminal_tabs().iter().map(|t| t.entity_id()).collect();
            ws.bar_order_ids()
                .into_iter()
                .map(|e| {
                    if terminals.contains(&e) {
                        "terminal".to_string()
                    } else {
                        ws.query_tabs().into_iter().find(|q| q.entity_id() == e).map(|q| q.read(cx).sql(cx)).unwrap_or_default()
                    }
                })
                .collect::<Vec<_>>()
        })
    };
    let before = kinds(&ui, cx);
    assert_eq!(before, vec!["SELECT 'first';".to_string(), "terminal".into(), "SELECT 'second';".into()]);
    ui.act(cx, |window, cx| ui.workspace.update(cx, |ws, cx| ws.request_close_connection(id, window, cx)));
    // Phase 21: closing asks once; without the answer nothing closed and
    // this test passed without reopening anything.
    ui.confirm_disconnect(cx);
    assert!(!ui.workspace.read_with(cx, |ws, _| ws.open_connections().contains(&id)), "closed");
    ui.act(cx, |window, cx| ui.workspace.update(cx, |ws, cx| ws.open_connection(id, window, cx)));
    cx.run_until_parked();
    assert_eq!(kinds(&ui, cx), before, "the same tabs come back in the same mixed order");
}

fn move_to(ui: &Ui, cx: &mut TestAppContext, id: EntityId, to: usize) -> bool {
    let connection = profile().id;
    ui.workspace.update(cx, |ws, cx| ws.move_bar_tab(connection, id, to, cx))
}

#[gpui_kit::test]
fn a_tab_moved_in_the_bar_is_drawn_there_and_the_front_tab_stays_in_front(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let (q1, t, q2) = query_terminal_query(&ui, cx);
    let scratch = scratch(&ui, cx);
    assert_eq!(front(&ui, cx), Some(q2), "the last opened is in front");
    // The front tab goes to the first place after the scratch tab.
    assert!(move_to(&ui, cx, q2, 0), "it moved");
    cx.run_until_parked();
    assert_eq!(order(&ui, cx), vec![q2, q1, t]);
    assert_eq!(front(&ui, cx), Some(q2), "moving a tab never changes which one is open");
    ui.look(cx, |w, _| {
        let first = w.find(("close-tab", q2.as_u64())).bounds();
        let second = w.find(("close-tab", q1.as_u64())).bounds();
        assert!(first.origin.x < second.origin.x, "drawn first: {first:?} before {second:?}");
    });
    // A back tab goes last; asking for the place it has changes nothing.
    assert!(move_to(&ui, cx, q1, usize::MAX));
    assert_eq!(order(&ui, cx), vec![q2, t, q1]);
    assert!(!move_to(&ui, cx, q1, usize::MAX), "already last: nothing changed");
    // The scratch tab is pinned: it is no place of the bar and never moves.
    assert!(!move_to(&ui, cx, scratch, 0), "the scratch tab does not move");
    assert_eq!(order(&ui, cx), vec![q2, t, q1]);
    assert_eq!(ui.tabs(cx).first().map(|t| t.entity_id()), Some(scratch), "the scratch tab is still first");
}

fn can_move(ui: &Ui, cx: &mut TestAppContext) -> (bool, bool) {
    ui.workspace.read_with(cx, |ws, _| ws.front_tab_can_move())
}

/// Board tabs-reorder: Move tab left / right (keys, tab menu, palette)
/// shift the tab in front one place, stop at both ends, and never change
/// which tab is open. The tab menu's items are off where `can_move` says.
#[gpui_kit::test]
fn move_tab_left_and_right_move_the_front_tab_one_place_and_stop_at_the_ends(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let (q1, t, q2) = query_terminal_query(&ui, cx);
    assert_eq!((order(&ui, cx), can_move(&ui, cx)), (vec![q1, t, q2], (true, false)), "the last tab: only left is on");
    run(&ui, cx, ShellCommand::MoveTabRight);
    assert_eq!(order(&ui, cx), vec![q1, t, q2], "at the right end: nothing");
    run(&ui, cx, ShellCommand::MoveTabLeft);
    assert_eq!(order(&ui, cx), vec![q1, q2, t]);
    assert_eq!(front(&ui, cx), Some(q2), "the moved tab stays in front");
    assert_eq!(can_move(&ui, cx), (true, true), "in the middle: both are on");
    run(&ui, cx, ShellCommand::MoveTabLeft);
    assert_eq!(order(&ui, cx), vec![q2, q1, t]);
    assert_eq!(can_move(&ui, cx), (false, true), "the first place: only right is on");
    run(&ui, cx, ShellCommand::MoveTabLeft);
    assert_eq!(order(&ui, cx), vec![q2, q1, t], "at the left end (after the scratch tab): nothing");
    run(&ui, cx, ShellCommand::MoveTabRight);
    run(&ui, cx, ShellCommand::MoveTabRight);
    assert_eq!(order(&ui, cx), vec![q1, t, q2]);
    assert_eq!(front(&ui, cx), Some(q2));
}

/// The pinned scratch tab never moves and offers no move; a moved terminal
/// keeps the name it showed.
#[gpui_kit::test]
fn the_scratch_tab_offers_no_move_and_a_moved_terminal_keeps_its_name(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let (q1, t, q2) = query_terminal_query(&ui, cx);
    let s = scratch(&ui, cx);
    cx.run_until_parked();
    let named = |ui: &Ui, cx: &mut TestAppContext| ui.workspace.read_with(cx, |ws, _| ws.tab_labels_shown().into_iter().find(|(id, _)| *id == t).map(|(_, l)| l));
    let name = named(&ui, cx);
    assert!(name.is_some(), "the terminal was drawn with a name");
    // The terminal in front, moved to the first place and back.
    run(&ui, cx, ShellCommand::PrevQueryTab);
    assert_eq!(front(&ui, cx), Some(t));
    run(&ui, cx, ShellCommand::MoveTabLeft);
    assert_eq!(order(&ui, cx), vec![t, q1, q2], "a terminal moves like any tab");
    cx.run_until_parked();
    assert_eq!(named(&ui, cx), name, "moving does not rename a terminal");
    // The scratch tab in front: no move, nothing changes.
    for _ in 0..3 {
        run(&ui, cx, ShellCommand::NextQueryTab);
    }
    assert_eq!(front(&ui, cx), Some(s), "the scratch tab in front (after the last tab, wrapping)");
    assert_eq!(can_move(&ui, cx), (false, false), "no move offered");
    run(&ui, cx, ShellCommand::MoveTabLeft);
    run(&ui, cx, ShellCommand::MoveTabRight);
    assert_eq!(order(&ui, cx), vec![t, q1, q2], "the bar is as it was");
    assert_eq!(ui.tabs(cx).first().map(|x| x.entity_id()), Some(s), "the scratch tab is still first");
    assert_eq!(front(&ui, cx), Some(s));
}

/// The drop path: what the strip's drop handler calls. The pointer's last
/// move says where; the scratch tab, nowhere and another connection's bar
/// refuse. (The headless driver cannot drag with a pointer, so the pointer
/// move is set directly; where a pointer lands is `drop_place`'s test.)
#[gpui_kit::test]
fn a_dropped_tab_moves_where_the_pointer_was_and_refusals_change_nothing(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let (q1, t, q2) = query_terminal_query(&ui, cx);
    let connection = profile().id;
    let drop = |ui: &Ui, cx: &mut TestAppContext, id: EntityId, from: usize, to: Option<usize>, refused: bool, on: uuid::Uuid| {
        ui.workspace.update(cx, |ws, cx| {
            ws.hover_tab_drag(id, from, to, refused);
            ws.finish_tab_drag(on, id, cx)
        })
    };
    assert!(!drop(&ui, cx, q2, 2, Some(0), true, connection), "over the scratch tab: refused");
    assert!(!drop(&ui, cx, q2, 2, None, false, connection), "outside the strip: nothing");
    assert!(!drop(&ui, cx, q2, 2, Some(0), false, uuid::Uuid::new_v4()), "another connection's bar: refused");
    assert_eq!(order(&ui, cx), vec![q1, t, q2], "refusals change nothing");
    assert!(drop(&ui, cx, q2, 2, Some(0), false, connection), "dropped before the first tab");
    assert_eq!(order(&ui, cx), vec![q2, q1, t]);
    assert!(drop(&ui, cx, q2, 0, Some(2), false, connection), "dropped after the last tab");
    assert_eq!(order(&ui, cx), vec![q1, t, q2]);
    assert!(!drop(&ui, cx, q2, 2, Some(2), false, connection), "dropped where it stood: unchanged");
    assert_eq!(front(&ui, cx), Some(q2), "dropping never changes which tab is open");
}

/// A moved order is what the session keeps: closing the connection and
/// opening it again brings the tabs back in the moved order.
#[gpui_kit::test]
fn a_moved_order_is_kept_with_the_session(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let id = profile().id;
    query_terminal_query(&ui, cx);
    let sql = |ui: &Ui, cx: &mut TestAppContext| {
        ui.workspace.read_with(cx, |ws, cx| {
            let terminals: Vec<EntityId> = ws.terminal_tabs().iter().map(|t| t.entity_id()).collect();
            ws.bar_order_ids()
                .into_iter()
                .map(|e| {
                    if terminals.contains(&e) {
                        "terminal".to_string()
                    } else {
                        ws.query_tabs().into_iter().find(|q| q.entity_id() == e).map(|q| q.read(cx).sql(cx)).unwrap_or_default()
                    }
                })
                .collect::<Vec<_>>()
        })
    };
    run(&ui, cx, ShellCommand::MoveTabLeft);
    run(&ui, cx, ShellCommand::MoveTabLeft);
    let moved = sql(&ui, cx);
    assert_eq!(moved, vec!["SELECT 'second';".to_string(), "SELECT 'first';".into(), "terminal".into()]);
    ui.act(cx, |window, cx| ui.workspace.update(cx, |ws, cx| ws.request_close_connection(id, window, cx)));
    ui.confirm_disconnect(cx);
    ui.act(cx, |window, cx| ui.workspace.update(cx, |ws, cx| ws.open_connection(id, window, cx)));
    cx.run_until_parked();
    assert_eq!(sql(&ui, cx), moved, "the same tabs come back in the moved order");
}
