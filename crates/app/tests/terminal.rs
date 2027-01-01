//! Headless UI integration tests for terminal tabs (phase 6 step 4): ⌃`
//! opens one on the connection in front, in its tab strip after the query
//! tabs; several are numbered; a query tab chosen comes back in front; ⌘W
//! closes the terminal in front; a run that never finishes is stopped with
//! Esc. No display and no database: runs are simulated (see `common`).
//!
//! Run: `cargo test -p jnana --test app terminal::`.


use std::rc::Rc;

use crate::common::*;
use gpui_kit::{Entity, Keystroke, TestAppContext};
#[allow(unused_imports)]
use gpui_kit::test::{TestQueryExt as _, TestWindowExt as _};
use jnana_terminal::TerminalTab;
use jnana_terminal::suggest::{FooterKeys, ListDirection};

fn terminals(ui: &Ui, cx: &mut TestAppContext) -> Vec<Entity<TerminalTab>> {
    ui.workspace.read_with(cx, |ws, _| ws.terminal_tabs())
}

fn front_terminal(ui: &Ui, cx: &mut TestAppContext) -> Option<Entity<TerminalTab>> {
    ui.workspace.read_with(cx, |ws, _| ws.front_terminal())
}

/// A connection only the person can open (no database password kept, and its
/// SSH host refused one): an agent's `open_terminal` sends nothing, asks
/// nothing and says it waits for them.
#[gpui_kit::test]
fn an_agent_never_presses_for_a_refused_tunnel(cx: &mut TestAppContext) {
    use gpui_kit::component::WindowExt as _;
    let ui = boot(cx);
    ui.settle_connection(cx);
    cx.update(|cx| jnana::agents::hold_for_test("QaBot", profile().id, cx));
    let mut tunnelled = jnana_db::ConnectionProfile::new(jnana_db::Engine::Postgres);
    tunnelled.name = "tunnelled".into();
    tunnelled.password_source = jnana_db::PasswordSource::AskEachTime;
    tunnelled.ssh = Some(jnana_db::SshTunnel::new("bastion.example.com", "app"));
    let id = tunnelled.id;
    cx.update(|cx| jnana_connections::ProfileStore::global(cx).update(cx, |s, cx| s.insert_for_test(tunnelled, cx)));
    cx.run_until_parked();
    cx.update(|cx| {
        jnana_connections::ConnectionRegistry::global(cx).update(cx, |r, cx| {
            r.fail_for_test(id, "bastion.example.com refused the sign-in.", std::time::SystemTime::now(), cx);
            r.set_failed_by_for_test(id, jnana_db::Speaker::Ssh, cx);
        })
    });
    cx.run_until_parked();
    let out = tool(&ui, cx, "open_terminal", serde_json::json!({ "connection": "tunnelled", "reason": "Look" }));
    assert!(out.to_string().contains("waits for the user"), "{out}");
    let status = cx.update(|cx| jnana_connections::ConnectionRegistry::global(cx).read(cx).status(id));
    assert!(matches!(status, jnana_connections::ConnStatus::Failed(_)), "no connect was started: {status:?}");
    ui.look(cx, |window, cx| assert!(!window.has_active_dialog(cx), "no card and no prompt"));
    assert!(ui.workspace.read_with(cx, |ws, _| ws.terminals_of(id).is_empty()));
}

fn titles(ui: &Ui, cx: &mut TestAppContext) -> Vec<String> {
    terminals(ui, cx).iter().map(|t| t.read_with(cx, |t, _| t.title().to_string())).collect()
}

/// Opens a terminal with ⌃` whose runs are simulated and never finish.
fn open_simulated(ui: &Ui, cx: &mut TestAppContext) -> Entity<TerminalTab> {
    ui.press(cx, "ctrl-`");
    let tab = front_terminal(ui, cx).expect("⌃` brings the new terminal in front");
    ui.act(cx, |_, cx| tab.update(cx, |t, _| t.simulate(Rc::new(|_| None))));
    tab
}

#[gpui_kit::test]
fn ctrl_backtick_opens_numbered_terminals_on_the_front_connection(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let queries = ui.tabs(cx);
    ui.press(cx, "ctrl-`");
    let first = front_terminal(&ui, cx).expect("in front");
    assert_eq!(first.read_with(cx, |t, _| t.connection()), profile().id, "on the connection in front");
    assert_eq!(ui.tabs(cx), queries, "the query tabs stay as they were");
    ui.press(cx, "ctrl-`");
    assert_eq!(titles(&ui, cx), vec!["Terminal", "Terminal 2"]);
    assert_ne!(front_terminal(&ui, cx), Some(first), "the newer one is in front");
}

#[gpui_kit::test]
fn a_new_query_tab_comes_in_front_of_the_terminal(cx: &mut TestAppContext) {
    let ui = boot(cx);
    ui.press(cx, "ctrl-`");
    assert!(front_terminal(&ui, cx).is_some());
    ui.press(cx, "secondary-t");
    assert_eq!(front_terminal(&ui, cx), None, "the query tab is in front");
    assert_eq!(terminals(&ui, cx).len(), 1, "the terminal stays in the strip");
}

#[gpui_kit::test]
fn close_tab_closes_the_terminal_in_front_and_renumbers_the_rest(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let queries = ui.tabs(cx);
    ui.press(cx, "ctrl-`");
    let first = terminals(&ui, cx)[0].clone();
    ui.press(cx, "ctrl-`");
    ui.act(cx, |window, cx| {
        ui.workspace.update(cx, |ws, cx| ws.run_command(jnana::workspace::ShellCommand::CloseTab, window, cx))
    });
    assert_eq!(terminals(&ui, cx), vec![first], "the one in front closed");
    assert_eq!(titles(&ui, cx), vec!["Terminal"]);
    assert_eq!(ui.tabs(cx), queries, "no query tab closed");
}

#[gpui_kit::test]
fn esc_stops_a_run_that_never_finishes(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let tab = open_simulated(&ui, cx);
    ui.act(cx, |window, cx| tab.update(cx, |t, cx| t.submit("select pg_sleep(600);", window, cx)));
    assert!(tab.read_with(cx, |t, _| t.is_running()), "running");
    assert_eq!(tab.read_with(cx, |t, _| t.blocks().len()), 1, "one block for the statement");
    ui.act(cx, |_, cx| tab.update(cx, |t, cx| t.cancel(cx)));
    assert!(!tab.read_with(cx, |t, _| t.is_running()), "stopped");
}

/// The block's margin state line.
fn block_state(id: u64) -> gpui_kit::ElementId {
    gpui_kit::ElementId::NamedInteger("terminal-block-state".into(), id)
}

/// ER5/ST22: the one spinner shows only while the statement runs (margin,
/// prompt, tab, status bar) and becomes its end state's mark when it ends;
/// the clock freezes; "Still running" comes only after 1 s, with no second
/// spinner; "Running" and the end are announced once each, never per tick.
#[gpui_kit::test]
fn the_spinner_runs_only_while_the_statement_does(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let tab = open_simulated(&ui, cx);
    ui.act(cx, |window, cx| {
        tab.update(cx, |t, cx| {
            t.submit("select pg_sleep(600);", window, cx);
            t.hold_running_clock_for_test();
        })
    });
    let id = tab.read_with(cx, |t, _| t.blocks()[0].id);
    ui.look(cx, |w, _| {
        assert!(w.find_all("state-mark-running").len() >= 3, "margin, prompt and tab (and the bar) turn");
        assert!(w.find(block_state(id)).label().is_some_and(|l| l.starts_with("Running · ")), "heard as Running · time");
        assert!(w.try_find("terminal-prompt-running").is_some(), "the prompt says running");
        assert!(w.try_find("status-terminal-running").is_some(), "the status bar says so");
        assert!(w.try_find(gpui_kit::ElementId::NamedInteger("terminal-still-running".into(), id)).is_none(), "not before 1 s");
    });
    // Ticks don't announce.
    ui.act(cx, |_, cx| tab.update(cx, |t, _| t.age_running_for_test(std::time::Duration::from_millis(1_500))));
    cx.executor().advance_clock(std::time::Duration::from_millis(500));
    cx.run_until_parked();
    ui.look(cx, |w, _| {
        assert!(w.try_find(gpui_kit::ElementId::NamedInteger("terminal-still-running".into(), id)).is_some(), "past 1 s: one quiet line");
        let label = w.find(block_state(id)).label().unwrap_or_default().to_string();
        let secs: f32 = label.trim_start_matches("Running · ").trim_end_matches(" s").parse().unwrap_or_default();
        assert!(secs >= 1.5, "the clock ticks, one decimal: {label}");
    });
    assert_eq!(tab.read_with(cx, |t, _| t.announcements().to_vec()), ["Running"], "once at the start, not per tick");
    ui.act(cx, |_, cx| tab.update(cx, |t, cx| t.cancel(cx)));
    cx.run_until_parked();
    let frozen = tab.read_with(cx, |t, _| t.blocks()[0].elapsed);
    ui.look(cx, |w, _| {
        assert!(w.find_all("state-mark-running").is_empty(), "no spinner once it ended");
        assert!(w.try_find("state-mark-not-run").is_some(), "its end state's mark");
        assert!(w.try_find("terminal-prompt-running").is_none() && w.try_find("status-terminal-running").is_none());
    });
    let said = tab.read_with(cx, |t, _| t.announcements().to_vec());
    assert_eq!(said.len(), 2, "the end, once: {said:?}");
    assert!(said[1].starts_with("Cancelled · "), "{said:?}");
    cx.executor().advance_clock(std::time::Duration::from_secs(3));
    cx.run_until_parked();
    assert_eq!(tab.read_with(cx, |t, _| t.blocks()[0].elapsed), frozen, "the clock froze at the end");
    assert_eq!(tab.read_with(cx, |t, _| t.announcements().len()), 2);
}

/// The transaction line (TL, 13 Dec): two autocommitted writes in a row
/// are two one-block spans, dot, line, dot each, with about 31 px between
/// the first's end dot and the next one's start dot; both solid and in
/// ochre, as every committed write however it was allowed.
#[gpui_kit::test]
fn two_transactions_in_a_row_leave_a_gap_between_their_dots(cx: &mut TestAppContext) {
    use jnana_terminal::block::LineTone;
    use jnana_terminal::txn_line::ink;
    let ui = boot(cx);
    ui.press(cx, "ctrl-`");
    let tab = front_terminal(&ui, cx).expect("a terminal");
    ui.act(cx, |_, cx| {
        tab.update(cx, |t, _| {
            t.simulate(Rc::new(|sql| {
                Some(jnana_db::Gated::Ran(jnana_db::StatementResult {
                    kind: jnana_db::StatementKind::Write,
                    sql: sql.into(),
                    outcome: jnana_db::Outcome::Affected(1),
                    elapsed: std::time::Duration::ZERO,
                    error_kind: None,
                    note: None,
                    warnings: 0,
                    sent: None,
                }))
            }))
        })
    });
    for sql in ["update items set n = 1 where id = 1;", "update items set n = 2 where id = 2;"] {
        ui.act(cx, |window, cx| tab.update(cx, |t, cx| t.submit(sql, window, cx)));
        cx.run_until_parked();
    }
    let ids: Vec<u64> = tab.read_with(cx, |t, _| t.blocks().iter().map(|b| b.id).collect());
    let [a, b] = ids[..] else { panic!("two blocks: {ids:?}") };
    let name = |s: String| gpui_kit::ElementId::Name(s.into());
    ui.look(cx, |w, cx| {
        for id in [a, b] {
            assert_eq!(w.find(name(format!("terminal-txn-{id}"))).label(), Some("Write, autocommitted"));
            assert!(w.try_find(name(format!("terminal-txn-{id}-start"))).is_some() && w.try_find(name(format!("terminal-txn-{id}-end"))).is_some(), "dot, line, dot");
        }
        let end = w.find(name(format!("terminal-txn-{a}-end"))).bounds();
        let start = w.find(name(format!("terminal-txn-{b}-start"))).bounds();
        let gap = start.origin.y - (end.origin.y + end.size.height);
        assert!(gap > gpui_kit::px(26.) && gap < gpui_kit::px(36.), "about 31 px between the spans: {gap:?}");
        // Colours: ochre wherever it wrote, open or committed; red, and rose at 70 %.
        let theme = gpui_kit::component::ActiveTheme::theme(cx).clone();
        assert_eq!(ink(LineTone::Saved, false, cx), theme.warning);
        assert_eq!(ink(LineTone::Open, false, cx), theme.warning);
        assert_eq!(ink(LineTone::Failed, false, cx), theme.danger);
        assert_eq!(ink(LineTone::Saved, true, cx), theme.danger, "a failed write is red in any span");
        assert_eq!(ink(LineTone::RolledBack, false, cx), jnana_ui::Accent::RolledBack.color(cx).opacity(0.7));
        assert_eq!(jnana_terminal::txn_line::thin_ink(LineTone::Saved, cx), theme.warning.opacity(0.55));
    });
}

/// QA P20-10: a sideways trackpad swipe over a wide result (dx 40, dy 6)
/// scrolls the grid only; the transcript doesn't drift up or down. A
/// mainly vertical gesture over the grid still scrolls the transcript.
#[gpui_kit::test]
fn a_sideways_swipe_over_a_wide_result_never_scrolls_the_transcript(cx: &mut TestAppContext) {
    use gpui_kit::{PlatformInput, ScrollDelta, ScrollEvent, TouchPhase, point, px};
    let ui = boot(cx);
    ui.press(cx, "ctrl-`");
    let tab = front_terminal(&ui, cx).expect("a terminal");
    ui.act(cx, |_, cx| {
        tab.update(cx, |t, _| {
            t.simulate(Rc::new(|sql| {
                let outcome = if sql.contains("wide") {
                    jnana_db::Outcome::Rows(jnana_db::ResultSet {
                        columns: vec![jnana_db::Column::new("id", "int4"), jnana_db::Column::new("label", "text")],
                        cells: (1..=3).flat_map(|i| [Some(i.to_string().into_boxed_str()), Some("x".repeat(400).into_boxed_str())]).collect(),
                        truncated: false,
                    })
                } else {
                    jnana_db::Outcome::Affected(0)
                };
                Some(jnana_db::Gated::Ran(jnana_db::StatementResult {
                    kind: jnana_db::StatementKind::Read,
                    sql: sql.into(),
                    outcome,
                    elapsed: std::time::Duration::ZERO,
                    error_kind: None,
                    note: None,
                    warnings: 0,
                    sent: None,
                }))
            }))
        })
    });
    // Enough blocks above it that the transcript can scroll.
    let many: String = (1..=30).map(|i| format!("select {i};\n")).collect();
    ui.act(cx, |window, cx| tab.update(cx, |t, cx| t.submit(&many, window, cx)));
    cx.run_until_parked();
    ui.act(cx, |window, cx| tab.update(cx, |t, cx| t.submit("select wide;", window, cx)));
    cx.run_until_parked();
    let wide = tab.read_with(cx, |t, _| t.blocks().last().map(|b| b.id)).expect("the wide block");
    let grid = gpui_kit::ElementId::NamedInteger("terminal-block-x".into(), wide);
    // A new result is the printed text ("Raw"), the surface that scrolls
    // sideways under the tab's own handler.
    let at = ui.look(cx, |w, _| w.find(grid.clone()).bounds().center());
    let swipe = |cx: &mut TestAppContext, dx: f32, dy: f32, phase: TouchPhase| {
        ui.act(cx, |window, cx| {
            window.dispatch_event(PlatformInput::Scroll(ScrollEvent { position: at, delta: ScrollDelta::Pixels(point(px(dx), px(dy))), touch_phase: phase, ..Default::default() }), cx);
        });
        ui.look(cx, |_, _| {});
    };
    let (page, grid_x) = tab.read_with(cx, |t, _| t.scroll_offsets_for_test(wide));
    swipe(cx, -40., 6., TouchPhase::Started);
    swipe(cx, -40., 6., TouchPhase::Moved);
    let (page_after, grid_after) = tab.read_with(cx, |t, _| t.scroll_offsets_for_test(wide));
    assert_eq!(page_after.y, page.y, "the transcript didn't move up or down");
    assert!(grid_after.x < grid_x.x, "the grid scrolled sideways: {grid_x:?} → {grid_after:?}");
    // A new, mainly vertical gesture over the grid scrolls the transcript.
    swipe(cx, 2., 30., TouchPhase::Started);
    let (page_v, _) = tab.read_with(cx, |t, _| t.scroll_offsets_for_test(wide));
    assert_ne!(page_v.y, page_after.y, "up and down still scrolls the transcript");
}

/// Board `terminal-zero-row`, with the app's real results grid: a SELECT
/// that matched nothing draws the grid's header and the terminal's "No
/// results found" under it, never the grid's own "No rows" body (its icon
/// landed in the header band). With 40 columns the header is far wider than
/// the block; the line is still centred on the block. Raw has neither.
#[gpui_kit::test]
fn a_result_with_no_rows_shows_the_header_and_the_terminal_s_own_line(cx: &mut TestAppContext) {
    let ui = boot(cx);
    ui.press(cx, "ctrl-`");
    let tab = front_terminal(&ui, cx).expect("a terminal");
    ui.act(cx, |_, cx| {
        tab.update(cx, |t, _| {
            t.simulate(Rc::new(|sql| {
                Some(jnana_db::Gated::Ran(jnana_db::StatementResult {
                    kind: jnana_db::StatementKind::Read,
                    sql: sql.into(),
                    outcome: jnana_db::Outcome::Rows(jnana_db::ResultSet {
                        columns: (1..=40).map(|i| jnana_db::Column::new(format!("held_{i}"), "text")).collect(),
                        cells: Vec::new(),
                        truncated: false,
                    }),
                    elapsed: std::time::Duration::ZERO,
                    error_kind: None,
                    note: None,
                    warnings: 0,
                    sent: None,
                }))
            }))
        })
    });
    ui.act(cx, |window, cx| tab.update(cx, |t, cx| t.submit("select * from orders where status = 'held';", window, cx)));
    cx.run_until_parked();
    let id = tab.read_with(cx, |t, _| t.blocks().last().map(|b| b.id)).expect("the block");
    let line = gpui_kit::ElementId::from(gpui_kit::SharedString::from(format!("terminal-block-empty-{id}")));
    let grid = gpui_kit::ElementId::NamedInteger("terminal-block-grid".into(), id);
    // A new result is Raw; the switch gives the grid.
    ui.look(cx, |w, _| assert!(w.try_find(grid.clone()).is_none(), "no grid in Raw"));
    ui.click_label(cx, "Grid");
    ui.look(cx, |_, _| {});
    // At rest the grid is one painted drawing, and its box names the columns.
    ui.look(cx, |w, _| {
        let said = w.find(grid.clone()).label().map(str::to_string).unwrap_or_default();
        assert!(said.starts_with("Result grid, 0 rows, columns held_1, held_2"), "{said}");
    });
    // Under the pointer (or an accessibility client) it is the live table,
    // whose header is in the tree; it is drawn once the table has been laid
    // out.
    ui.act(cx, |window, cx| window.hover(grid.clone(), cx));
    ui.look(cx, |_, _| {});
    ui.look(cx, |w, _| {
        let says = |words: &str| w.elements().iter().any(|e| e.label() == Some(words) || e.value() == Some(words));
        assert!(says("held_1"), "the grid's header shows its columns");
        assert!(w.try_find("grid-empty-title").is_none() && !says("No rows"), "the grid's own empty body is not drawn");
        let (line, grid) = (w.find(line.clone()), w.find(grid.clone()).bounds());
        assert_eq!(line.value(), Some("No results found"));
        let line = line.bounds();
        // The real header fills its box, so the box's edge is its bottom line.
        let header = w.find_by_label("held_1").bounds();
        assert!((grid.bottom() - header.bottom()).abs() <= gpui_kit::px(1.5), "the box ends at the header's line: {header:?} in {grid:?}");
        // The block's bottom edge is the next block's hairline.
        let block = w.find(gpui_kit::ElementId::NamedInteger("terminal-block".into(), id)).bounds();
        let (above, below) = (line.top() - grid.bottom(), block.bottom() - line.bottom());
        assert!(above >= gpui_kit::px(0.) && above < gpui_kit::px(8.) && below > gpui_kit::px(22.), "in the row under the header, over the last line: {above:?} above, {below:?} below");
        assert!((line.center().x - grid.center().x).abs() <= gpui_kit::px(1.), "centred on the block, not on the wide header: {line:?} under {grid:?}");
    });
    ui.click_label(cx, "Raw");
    ui.look(cx, |w, _| {
        assert!(w.try_find(line.clone()).is_none(), "Raw's printed result says it already");
        assert!(w.try_find(grid.clone()).is_none(), "and has no grid header");
    });
}

/// Board `compact-rows`: a Terminal result's rows are 22 px, however few.
#[gpui_kit::test]
fn a_terminal_result_has_compact_rows(cx: &mut TestAppContext) {
    let ui = boot(cx);
    ui.press(cx, "ctrl-`");
    let tab = front_terminal(&ui, cx).expect("a terminal");
    ui.act(cx, |_, cx| {
        tab.update(cx, |t, _| {
            t.simulate(Rc::new(|sql| {
                Some(jnana_db::Gated::Ran(jnana_db::StatementResult {
                    kind: jnana_db::StatementKind::Read,
                    sql: sql.into(),
                    outcome: jnana_db::Outcome::Rows(jnana_db::ResultSet {
                        columns: vec![jnana_db::Column::new("id", "int4")],
                        cells: (1..=3).map(|i| Some(i.to_string().into_boxed_str())).collect(),
                        truncated: false,
                    }),
                    elapsed: std::time::Duration::ZERO,
                    error_kind: None,
                    note: None,
                    warnings: 0,
                    sent: None,
                }))
            }))
        })
    });
    ui.act(cx, |window, cx| tab.update(cx, |t, cx| t.submit("select id from orders;", window, cx)));
    cx.run_until_parked();
    let id = tab.read_with(cx, |t, _| t.blocks().last().map(|b| b.id)).expect("the block");
    let grid = gpui_kit::ElementId::NamedInteger("terminal-block-grid".into(), id);
    // A new result is Raw; the switch gives the grid.
    ui.click_label(cx, "Grid");
    // The pointer makes it the live table, whose cells are in the tree.
    ui.look(cx, |_, _| {});
    ui.act(cx, |window, cx| window.hover(grid.clone(), cx));
    ui.look(cx, |_, _| {});
    ui.look(cx, |w, _| {
        let pitch = w.find("table-cell:1:0").bounds().top() - w.find("table-cell:0:0").bounds().top();
        assert_eq!(pitch, gpui_kit::px(22.));
    });
}

/// Sends one key through the window's own dispatch (as the automation
/// driver's `press` does) and says whether a binding took it, with the
/// focused key contexts and the bindings the key resolved to there.
fn press_and_explain(ui: &Ui, cx: &mut TestAppContext, key: &str) -> (bool, String) {
    let mut out = (false, String::new());
    ui.act(cx, |window, cx| {
        window.render_frame(cx);
        let keystroke = Keystroke::parse_with_os(key, cx.platform_info().os).expect("a valid key");
        let contexts = window.context_stack();
        let (bindings, _) = cx.key_bindings().borrow().bindings_for_input(&[keystroke.clone()], &contexts);
        let bound: Vec<String> = bindings
            .iter()
            .map(|b| format!("{} in {}", b.action().name(), b.predicate().map_or("any".to_string(), |p| p.to_string())))
            .collect();
        let handled = window.dispatch_keystroke(keystroke, cx);
        out = (handled, format!("contexts {contexts:?}, bindings {bound:?}"));
    });
    out
}

#[gpui_kit::test]
fn esc_and_ctrl_c_stop_a_run_from_the_prompt(cx: &mut TestAppContext) {
    let ui = boot(cx);
    for key in ["escape", "ctrl-c"] {
        let tab = open_simulated(&ui, cx);
        // As the driver's terminal_send: the text in the prompt, then Enter.
        ui.act(cx, |window, cx| {
            tab.update(cx, |t, cx| {
                t.type_input("select pg_sleep(600);", window, cx);
                t.enter(window, cx);
            })
        });
        assert!(tab.read_with(cx, |t, _| t.is_running()), "{key}: running");
        let (handled, why) = press_and_explain(&ui, cx, key);
        assert!(handled, "{key} was not handled: {why}");
        assert!(!tab.read_with(cx, |t, _| t.is_running()), "{key} stops the run: {why}");
    }
}

/// The settings sheet: it lists the client's settings and Jnana's Colour
/// results; its filter field keeps its own keys (↵, Tab, ↑ don't reach the
/// prompt, which would run or recall what is typed there); Colour results
/// flips without a block; closing it gives the prompt the focus back.
#[gpui_kit::test]
fn the_settings_sheet_keeps_its_keys_from_the_prompt(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let tab = open_simulated(&ui, cx);
    ui.act(cx, |window, cx| tab.update(cx, |t, cx| t.type_input("select pg_sleep(600);", window, cx)));
    ui.act(cx, |window, cx| tab.update(cx, |t, cx| t.open_settings(window, cx)));
    assert!(tab.read_with(cx, |t, _| t.settings_open()));
    let rows = tab.read_with(cx, |t, _| t.settings_rows());
    assert!(rows.len() > 1, "the client's settings and Colour results: {rows:?}");
    assert_eq!(rows.last().map(|r| r.key.as_str()), Some(jnana_terminal::settings::COLOUR_RESULTS));

    ui.type_text(cx, "timing");
    for key in ["enter", "tab", "up"] {
        let (_, why) = press_and_explain(&ui, cx, key);
        cx.run_until_parked();
        assert!(!tab.read_with(cx, |t, _| t.is_running()), "{key} in the filter ran the prompt: {why}");
        assert_eq!(tab.read_with(cx, |t, cx| t.input(cx)), "select pg_sleep(600);", "{key} in the filter changed the prompt: {why}");
    }

    let before = tab.read_with(cx, |t, _| t.colour_results());
    ui.act(cx, |window, cx| {
        tab.update(cx, |t, cx| t.set_setting(jnana_terminal::settings::COLOUR_RESULTS, &jnana_terminal::settings::SettingValue::Bool(!before), window, cx))
    });
    assert_eq!(tab.read_with(cx, |t, _| t.colour_results()), !before, "Colour results flips");
    assert!(!tab.read_with(cx, |t, _| t.is_running()), "Jnana's own setting runs nothing");

    ui.act(cx, |window, cx| tab.update(cx, |t, cx| t.close_settings(window, cx)));
    assert!(!tab.read_with(cx, |t, _| t.settings_open()));
}

/// ⌃R from the prompt: it searches History for the words typed, this
/// connection's runs first; Tab widens it to every connection; ↓ picks the
/// next; ↵ puts that statement in the prompt and closes; Esc closes
/// without changing the prompt.
#[gpui_kit::test]
fn ctrl_r_searches_history_and_puts_the_pick_in_the_prompt(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let history = ui
        .workspace
        .read_with(cx, |_, cx| jnana_connections::StatementLog::global(cx).read(cx).history())
        .expect("History is open in the test process");
    let (here, elsewhere) = (profile().id, uuid::Uuid::new_v4());
    let now = chrono::Local::now();
    let runs = [(here, "select * from zz_search_orders"), (here, "select count(*) from zz_search_orders"), (elsewhere, "select 1 from zz_search_orders_too")];
    for (i, (connection, sql)) in runs.into_iter().enumerate() {
        history
            .record(jnana_db::HistoryEntry {
                at: now - chrono::Duration::minutes(10 - i as i64),
                connection,
                sql: sql.into(),
                elapsed: std::time::Duration::from_millis(5),
                summary: "1 row".into(),
                ok: true,
                file: None,
            })
            .expect("record a run");
    }
    history.flush();

    let tab = open_simulated(&ui, cx);
    ui.act(cx, |window, cx| tab.update(cx, |t, cx| t.type_input("zz_search", window, cx)));
    ui.press(cx, "ctrl-r");
    let search = tab.read_with(cx, |t, _| t.search().cloned()).expect("⌃R opens the search");
    let found = |cx: &mut TestAppContext| search.read_with(cx, |s, _| s.results().iter().map(|e| e.sql.clone()).collect::<Vec<_>>());
    // The prompt's text is the query; this connection's runs, newest first.
    assert_eq!(found(cx), ["select count(*) from zz_search_orders", "select * from zz_search_orders"]);

    let (_, why) = press_and_explain(&ui, cx, "tab");
    cx.run_until_parked();
    assert_eq!(search.read_with(cx, |s, _| s.scope()), jnana_terminal::history::Scope::AllConnections, "Tab widens the scope: {why}");
    assert_eq!(found(cx).first().map(String::as_str), Some("select 1 from zz_search_orders_too"), "the other connection's newer run first");
    assert_eq!(found(cx).len(), 3);

    ui.press(cx, "down");
    ui.press(cx, "down");
    ui.press(cx, "down");
    let picked = search.read_with(cx, |s, _| s.selected().map(|e| e.sql.clone())).expect("a pick");
    assert_eq!(picked, "select * from zz_search_orders", "↓ stops at the last");
    ui.press(cx, "enter");
    assert!(tab.read_with(cx, |t, _| t.search().is_none()), "↵ closes the search");
    assert_eq!(tab.read_with(cx, |t, cx| t.input(cx)), picked, "↵ puts the statement in the prompt");
    assert!(!tab.read_with(cx, |t, _| t.is_running()), "↵ doesn't run it");

    // Esc: closed, the prompt as it was.
    ui.press(cx, "ctrl-r");
    assert!(tab.read_with(cx, |t, _| t.search().is_some()));
    ui.press(cx, "escape");
    assert!(tab.read_with(cx, |t, _| t.search().is_none()), "Esc closes the search");
    assert_eq!(tab.read_with(cx, |t, cx| t.input(cx)), picked);
}

// ---------------------------------------------------------------------------
// Phase 12d: query names in the terminal (board TerminalRules).
// ---------------------------------------------------------------------------

/// Opens a terminal with ⌃` whose runs are simulated and answer at once.
fn open_answering(ui: &Ui, cx: &mut TestAppContext) -> Entity<TerminalTab> {
    ui.press(cx, "ctrl-`");
    let tab = front_terminal(ui, cx).expect("in front");
    ui.act(cx, |_, cx| {
        tab.update(cx, |t, _| {
            t.simulate(Rc::new(|sql| {
                Some(jnana_db::Gated::Ran(jnana_db::StatementResult {
                    kind: jnana_db::StatementKind::Read,
                    sql: sql.into(),
                    outcome: jnana_db::Outcome::Affected(0),
                    elapsed: std::time::Duration::ZERO,
                    error_kind: None,
                    note: None,
                    warnings: 0,
                    sent: None,
                }))
            }))
        })
    });
    tab
}

#[gpui_kit::test]
fn several_statements_are_one_block_each_with_its_own_name(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let tab = open_answering(&ui, cx);
    ui.act(cx, |window, cx| tab.update(cx, |t, cx| t.submit("select * from payments where status = 'failed';\n-- jnana: My refunds\nselect * from refunds;\n-- a note\nselect 1;", window, cx)));
    cx.run_until_parked();
    let blocks = tab.read_with(cx, |t, _| t.blocks().iter().map(|b| (b.input.clone(), b.name.clone())).collect::<Vec<_>>());
    assert_eq!(blocks.len(), 3, "one block per statement");
    assert_eq!(blocks[0].1.as_ref().map(|n| n.by.clone()), Some(jnana_terminal::NameBy::Jnana), "named by Jnana");
    assert_eq!(blocks[1].1.as_ref().map(|n| n.text.as_str()), Some("My refunds"), "the typed name, as is");
    assert_eq!(blocks[1].1.as_ref().map(|n| n.by.clone()), Some(jnana_terminal::NameBy::User));
    assert_eq!(blocks[2].1, None, "another comment above: no name");
    assert!(blocks[1].0.starts_with("-- jnana: My refunds"), "each block shows its statement as typed");
    // ↑ brings back the SQL only.
    ui.press(cx, "up");
    assert!(!tab.read_with(cx, |t, cx| t.input(cx)).contains("-- jnana:"));
}

#[gpui_kit::test]
fn commands_and_transaction_control_are_not_named(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let tab = open_answering(&ui, cx);
    for input in ["BEGIN;", "SET search_path TO public;", "SHOW timezone;", "COMMIT;"] {
        ui.act(cx, |window, cx| tab.update(cx, |t, cx| t.submit(input, window, cx)));
        cx.run_until_parked();
    }
    assert!(tab.read_with(cx, |t, _| t.blocks().iter().all(|b| b.name.is_none())));
}

#[gpui_kit::test]
fn rename_on_the_block_is_the_users_name(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let tab = open_answering(&ui, cx);
    ui.act(cx, |window, cx| tab.update(cx, |t, cx| t.submit("select * from orders;", window, cx)));
    cx.run_until_parked();
    let id = tab.read_with(cx, |t, _| t.blocks()[0].id);
    let before = tab.read_with(cx, |t, _| t.blocks()[0].name.clone()).expect("named by Jnana");
    let new = tab.update(cx, |t, cx| t.rename_block(id, Some("All the orders"), cx)).expect("renamed");
    assert_eq!((new.text.as_str(), new.by.clone(), new.was.clone()), ("All the orders", jnana_terminal::NameBy::User, Some(before.text.clone())));
    let back = tab.update(cx, |t, cx| t.rename_block(id, None, cx)).expect("Let Jnana name it");
    assert_eq!(back.text, before.text);
}

// ---------------------------------------------------------------------------
// Phase 13c: suggestions at the prompt (boards Terminal, Keys). Words come
// from SQL keywords, which need no catalog: typing "sel" gives the grey text
// "ect".
// ---------------------------------------------------------------------------

/// Types `text` at the prompt and waits out the suggestion pause.
fn type_and_pause(ui: &Ui, cx: &mut TestAppContext, text: &str) {
    ui.type_text(cx, text);
    cx.executor().advance_clock(std::time::Duration::from_millis(200));
    cx.run_until_parked();
}

fn prompt(tab: &Entity<TerminalTab>, cx: &mut TestAppContext) -> String {
    tab.read_with(cx, |t, cx| t.input(cx))
}

fn grey(tab: &Entity<TerminalTab>, cx: &mut TestAppContext) -> Option<String> {
    tab.read_with(cx, |t, _| t.suggestions().grey().map(|g| g.text))
}

/// Runs twelve statements so there is output above the prompt and the list
/// has room to open upward (with no room it opens below, where ↓ chooses
/// instead). `values` keeps the words the tests type out of these runs'
/// History. Leaves the prompt empty and focused.
fn fill_above(ui: &Ui, tab: &Entity<TerminalTab>, cx: &mut TestAppContext) {
    for i in 0..12 {
        ui.act(cx, |window, cx| tab.update(cx, |t, cx| t.type_input(&format!("values ({i});"), window, cx)));
        ui.press(cx, "enter");
    }
    cx.run_until_parked();
    assert_eq!(tab.read_with(cx, |t, _| t.blocks().len()), 12);
    ui.act(cx, |window, cx| tab.update(cx, |t, cx| t.focus_prompt(window, cx)));
}

/// Where the list opened, read after drawing a frame (the direction is
/// decided while the frame is laid out).
fn list_direction(ui: &Ui, tab: &Entity<TerminalTab>, cx: &mut TestAppContext) -> Option<ListDirection> {
    ui.look(cx, |_, cx| tab.read(cx).suggestion_list_direction())
}

#[gpui_kit::test]
fn the_prompt_suggests_and_its_keys_follow_the_terminal_rules(cx: &mut TestAppContext) {
    let ui = boot(cx);
    // Runs answer at once, so Enter's run ends and Esc never interrupts one.
    let tab = open_answering(&ui, cx);
    fill_above(&ui, &tab, cx);

    // Grey text after a half-typed keyword; nothing chosen yet.
    type_and_pause(&ui, cx, "sel");
    assert_eq!(grey(&tab, cx).as_deref(), Some("ect"));
    assert_eq!(tab.read_with(cx, |t, _| t.suggestions().chosen()), None);

    // Typing through keeps the rest.
    ui.type_text(cx, "e");
    assert_eq!(grey(&tab, cx).as_deref(), Some("ct"));

    // Tab takes the word; the prompt never gets a space or a menu.
    ui.press(cx, "tab");
    assert_eq!(prompt(&tab, cx), "select");
    assert_eq!(grey(&tab, cx), None);

    // Esc: hide the list, then clear the grey text, then clear the prompt.
    ui.act(cx, |window, cx| tab.update(cx, |t, cx| t.type_input("", window, cx)));
    type_and_pause(&ui, cx, "fro");
    assert_eq!(grey(&tab, cx).as_deref(), Some("m"));
    ui.press(cx, "escape");
    assert!(!tab.read_with(cx, |t, _| t.suggestions().is_open()), "first Esc hides the list");
    assert!(grey(&tab, cx).is_some());
    ui.press(cx, "escape");
    assert_eq!(grey(&tab, cx), None, "second Esc clears the grey text");
    assert_eq!(prompt(&tab, cx), "fro", "the prompt is untouched");
    ui.press(cx, "escape");
    assert_eq!(prompt(&tab, cx), "", "then Esc clears the prompt as today");

    // → at the end takes all of the grey text.
    type_and_pause(&ui, cx, "wher");
    ui.press(cx, "right");
    assert_eq!(prompt(&tab, cx), "where");

    // ↑ chooses from the upward list, mirrored: row 0 (the grey text) sits
    // nearest the prompt, so the first ↑ chooses it and each further ↑
    // counts upward. Tab inserts the chosen row.
    ui.act(cx, |window, cx| tab.update(cx, |t, cx| t.type_input("", window, cx)));
    type_and_pause(&ui, cx, "se");
    let rows = tab.read_with(cx, |t, _| t.suggestions().rows().iter().map(|r| r.text.clone()).collect::<Vec<_>>());
    assert!(rows.len() >= 2, "several keywords start with se: {rows:?}");
    assert_eq!(list_direction(&ui, &tab, cx), Some(ListDirection::Up), "output above the prompt: the list opens upward");
    ui.press(cx, "up");
    assert_eq!(tab.read_with(cx, |t, _| t.suggestions().chosen()), Some(0), "the first ↑ chooses the row nearest the prompt");
    ui.press(cx, "up");
    assert_eq!(tab.read_with(cx, |t, _| t.suggestions().chosen()), Some(1), "the next ↑ counts upward");
    ui.press(cx, "tab");
    assert!(rows[1].eq_ignore_ascii_case(&prompt(&tab, cx)), "the second row went in");

    // Enter runs what is typed, never a suggestion, even with a row chosen.
    // After ";" nothing is suggested on its own, so Ctrl+Space (⌥Esc on a
    // Mac) opens the list for the next statement.
    ui.act(cx, |window, cx| tab.update(cx, |t, cx| t.type_input("", window, cx)));
    type_and_pause(&ui, cx, "select 1;");
    ui.press(cx, jnana_ui::actions::SHOW_SUGGESTIONS_KEYS);
    cx.run_until_parked();
    assert!(tab.read_with(cx, |t, _| !t.suggestions().rows().is_empty()), "Ctrl+Space lists words even for an empty word");
    ui.press(cx, "up");
    assert!(tab.read_with(cx, |t, _| t.suggestions().chosen().is_some()), "a row is chosen before Enter");
    ui.press(cx, "enter");
    let ran = tab.read_with(cx, |t, _| t.blocks().last().map(|b| b.input.clone()));
    assert_eq!(ran.as_deref(), Some("select 1;"));

    // ↑ on an empty prompt is this tab's recall, as today.
    ui.press(cx, "escape");
    ui.press(cx, "up");
    assert_eq!(prompt(&tab, cx), "select 1;");

    // File paths keep today's completion: no grey text after \i.
    ui.act(cx, |window, cx| tab.update(cx, |t, cx| t.type_input("", window, cx)));
    type_and_pause(&ui, cx, "\\i ./");
    assert_eq!(grey(&tab, cx), None);
}

/// A fresh terminal has its prompt at the top: no room above, so the list
/// opens below it, and ↓ (not ↑) chooses row 0 first.
#[gpui_kit::test]
fn in_a_fresh_terminal_the_list_opens_below_and_down_chooses(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let tab = open_answering(&ui, cx);
    ui.act(cx, |window, cx| tab.update(cx, |t, cx| t.focus_prompt(window, cx)));

    type_and_pause(&ui, cx, "se");
    let rows = tab.read_with(cx, |t, _| t.suggestions().rows().len());
    assert!(rows >= 2, "several keywords start with se");
    assert_eq!(list_direction(&ui, &tab, cx), Some(ListDirection::Down), "no room above the prompt");
    assert_eq!(
        tab.read_with(cx, |t, _| t.suggestions().footer_keys(true)),
        FooterKeys::TerminalBelow,
        "nothing chosen yet: the footer for a list below"
    );
    assert_eq!(tab.read_with(cx, |t, _| t.suggestions().chosen()), None);

    ui.press(cx, "down");
    assert_eq!(tab.read_with(cx, |t, _| t.suggestions().chosen()), Some(0), "↓ chooses row 0, the one nearest the prompt");
    ui.press(cx, "down");
    assert_eq!(tab.read_with(cx, |t, _| t.suggestions().chosen()), Some(1), "the next ↓ counts downward");
}

/// A whole query from History, chosen in the list, replaces the statement:
/// the statement is struck through and the footer says Tab Replace.
#[gpui_kit::test]
fn choosing_a_whole_query_strikes_the_statement_it_replaces(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let history = ui
        .workspace
        .read_with(cx, |_, cx| jnana_connections::StatementLog::global(cx).read(cx).history())
        .expect("History is open in the test process");
    let sql = "select id, amount from zz_quokka_refunds where approved";
    history
        .record(jnana_db::HistoryEntry {
            at: chrono::Local::now() - chrono::Duration::minutes(5),
            connection: profile().id,
            sql: sql.into(),
            elapsed: std::time::Duration::from_millis(5),
            summary: "3 rows".into(),
            ok: true,
            file: None,
        })
        .expect("record a run");
    history.record_name(profile().id, None, sql, "Quokka refunds approved", jnana_db::history::NamedBy::User);
    history.flush();

    let tab = open_answering(&ui, cx);
    fill_above(&ui, &tab, cx);

    // The name matches fuzzily; no keyword or line starts with it, so the
    // query is the list's one row.
    type_and_pause(&ui, cx, "quokka");
    let rows = tab.read_with(cx, |t, _| t.suggestions().rows().iter().map(|r| r.text.clone()).collect::<Vec<_>>());
    assert_eq!(rows, [sql], "the named query is offered");
    assert_eq!(list_direction(&ui, &tab, cx), Some(ListDirection::Up));
    assert_eq!(tab.read_with(cx, |t, _| t.suggestion_replace_shown()), None, "nothing chosen yet");

    ui.press(cx, "up");
    assert_eq!(tab.read_with(cx, |t, _| t.suggestions().chosen()), Some(0));
    let shown = ui.look(cx, |_, cx| tab.read(cx).suggestion_replace_shown()).expect("a whole query is chosen");
    assert!(shown.struck, "the statement it replaces is struck through");
    assert_eq!(shown.footer, FooterKeys::Replace, "the footer says Tab Replace");

    // Tab replaces the statement with the query; the strike goes.
    ui.press(cx, "tab");
    assert_eq!(prompt(&tab, cx), sql);
    assert_eq!(tab.read_with(cx, |t, _| t.suggestion_replace_shown()), None);
}

/// A stale suggestion never lands: with "sel" typed and its grey "ect"
/// showing, ← moves the caret into the word (the text is unchanged), and
/// Tab then inserts nothing at the old caret ("seectl") and takes no grey.
#[gpui_kit::test]
fn tab_after_moving_the_caret_takes_no_stale_grey_text(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let tab = open_answering(&ui, cx);
    ui.act(cx, |window, cx| tab.update(cx, |t, cx| t.focus_prompt(window, cx)));

    type_and_pause(&ui, cx, "sel");
    assert_eq!(grey(&tab, cx).as_deref(), Some("ect"));

    ui.press(cx, "left");
    assert_eq!(prompt(&tab, cx), "sel", "← moves the caret only");

    ui.press(cx, "tab");
    cx.executor().advance_clock(std::time::Duration::from_millis(200));
    cx.run_until_parked();
    let text = prompt(&tab, cx);
    assert!(!text.contains("ect"), "no grey text went in: {text:?}");
    assert_eq!(text, "sel", "Tab after the caret moved changes nothing");
}

/// The user, 16 Dec: an agent's run of three statements whose second is a
/// DROP Jnana would ask about runs all three, with no question.
#[gpui_kit::test]
fn an_agent_run_goes_past_jnana_s_question(cx: &mut TestAppContext) {
    use std::cell::{Cell, RefCell};
    let ui = boot(cx);
    ui.press(cx, "ctrl-`");
    let tab = front_terminal(&ui, cx).expect("in front");
    let sent: Rc<RefCell<Vec<String>>> = Rc::default();
    // The DROP asks once per run; resubmitted with the token, it runs.
    let asked = Rc::new(Cell::new(false));
    {
        let (sent, asked) = (sent.clone(), asked.clone());
        ui.act(cx, |_, cx| {
            tab.update(cx, |t, _| {
                t.simulate(Rc::new(move |sql| {
                    if sql.trim_start().to_ascii_uppercase().starts_with("DROP") && !asked.replace(true) {
                        return Some(jnana_db::Gated::confirm_for_test(
                            vec![jnana_db::Reason::ImplicitCommit { verb: "DROP TABLE".into(), engine: jnana_db::Engine::Postgres }],
                            1,
                        ));
                    }
                    sent.borrow_mut().push(sql.to_string());
                    Some(jnana_db::Gated::Ran(jnana_db::StatementResult {
                        kind: jnana_db::StatementKind::Read,
                        sql: sql.into(),
                        outcome: jnana_db::Outcome::Affected(0),
                        elapsed: std::time::Duration::ZERO,
                        error_kind: None,
                        note: None,
                        warnings: 0,
                        sent: None,
                    }))
                }))
            })
        });
    }
    let script = "select 1;\ndrop table old_orders;\nselect 3;";
    let run = |cx: &mut TestAppContext| {
        ui.act(cx, |window, cx| tab.update(cx, |t, cx| assert!(t.run_as_agent(script, "Clean up", Some(1), Some("Claude Code"), window, cx))));
        cx.run_until_parked();
    };

    // The user, 16 Dec (item 3): Jnana's question never stops an agent's
    // statement: the run goes past it (its write card or Always allow
    // decided), and every statement runs in order.
    run(cx);
    assert!(asked.get(), "the gate did ask about the DROP");
    assert!(tab.read_with(cx, |t, _| t.pending_confirm()).is_none(), "no question opens for the agent's run");
    let ran = sent.borrow().clone();
    assert_eq!(ran.len(), 3, "select 1, the DROP, select 3: {ran:?}");
    assert!(ran[0].contains("select 1") && ran[1].to_ascii_lowercase().contains("drop table old_orders") && ran[2].contains("select 3"), "{ran:?}");
    assert!(!tab.read_with(cx, |t, _| t.is_running()), "the run ended");
}

/// A terminal whose DROP always asks (Jnana's question), recording every
/// statement the server got; the user's own run is open at the question
/// (an agent's run never stops there, 16 Dec).
fn question_open(cx: &mut TestAppContext) -> (Ui, Entity<TerminalTab>, Rc<std::cell::RefCell<Vec<String>>>, u64) {
    let ui = boot(cx);
    ui.press(cx, "ctrl-`");
    let tab = front_terminal(&ui, cx).expect("in front");
    let sent: Rc<std::cell::RefCell<Vec<String>>> = Rc::default();
    // The DROP asks once; resubmitted with the token (Run anyway), it runs.
    let asked = Rc::new(std::cell::Cell::new(false));
    {
        let sent = sent.clone();
        ui.act(cx, |_, cx| {
            tab.update(cx, |t, _| {
                t.simulate(Rc::new(move |sql| {
                    if sql.trim_start().to_ascii_uppercase().starts_with("DROP") && !asked.replace(true) {
                        return Some(jnana_db::Gated::confirm_for_test(
                            vec![jnana_db::Reason::ImplicitCommit { verb: "DROP TABLE".into(), engine: jnana_db::Engine::Postgres }],
                            1,
                        ));
                    }
                    sent.borrow_mut().push(sql.to_string());
                    Some(jnana_db::Gated::Ran(jnana_db::StatementResult {
                        kind: jnana_db::StatementKind::Read,
                        sql: sql.into(),
                        outcome: jnana_db::Outcome::Affected(0),
                        elapsed: std::time::Duration::ZERO,
                        error_kind: None,
                        note: None,
                        warnings: 0,
                        sent: None,
                    }))
                }))
            })
        });
    }
    ui.act(cx, |window, cx| tab.update(cx, |t, cx| t.focus_prompt(window, cx)));
    ui.type_text(cx, "drop table old_orders;");
    ui.press(cx, "enter");
    cx.run_until_parked();
    let (block, ..) = tab.read_with(cx, |t, _| t.pending_confirm()).expect("Jnana asks about the user's DROP");
    (ui, tab, sent, block)
}

fn drop_sent(sent: &Rc<std::cell::RefCell<Vec<String>>>) -> bool {
    sent.borrow().iter().any(|s| s.to_ascii_lowercase().contains("drop table"))
}

/// terminal-owner's answer audit: each way the question closes says how,
/// and only Run anyway runs the DROP.
#[gpui_kit::test]
fn esc_in_the_prompt_declines_the_question(cx: &mut TestAppContext) {
    let (ui, tab, sent, block) = question_open(cx);
    ui.act(cx, |window, cx| tab.update(cx, |t, cx| t.focus_prompt(window, cx)));
    ui.press(cx, "escape");
    cx.run_until_parked();
    assert_eq!(tab.read_with(cx, |t, _| t.confirm_answer(block)), Some(jnana_terminal::ConfirmAnswer::Esc));
    assert_eq!(tab.read_with(cx, |t, _| t.confirm_by(block)), Some(jnana_terminal::ConfirmBy::Esc));
    assert!(!drop_sent(&sent), "{:?}", sent.borrow());
}

#[gpui_kit::test]
fn esc_in_the_tab_body_declines_the_question(cx: &mut TestAppContext) {
    let (ui, tab, sent, block) = question_open(cx);
    ui.act(cx, |window, cx| {
        let handle = gpui_kit::Focusable::focus_handle(tab.read(cx), cx);
        window.focus(&handle, cx);
    });
    ui.press(cx, "escape");
    cx.run_until_parked();
    assert_eq!(tab.read_with(cx, |t, _| t.confirm_answer(block)), Some(jnana_terminal::ConfirmAnswer::Esc));
    assert_eq!(tab.read_with(cx, |t, _| t.confirm_by(block)), Some(jnana_terminal::ConfirmBy::Esc));
    assert!(!drop_sent(&sent), "{:?}", sent.borrow());
}

/// Esc with focus in another pane (the Connections page, as the palette's
/// Show Connections page leaves it: it takes the keyboard) leaves the
/// question open. (With nothing focused the window gives the keyboard back
/// to the tab in front, and the rail's button doesn't move the keyboard,
/// so neither is "elsewhere".)
#[gpui_kit::test]
fn esc_elsewhere_leaves_the_question_open(cx: &mut TestAppContext) {
    let (ui, tab, sent, _) = question_open(cx);
    ui.act(cx, |window, cx| window.dispatch_action(Box::new(jnana_ui::actions::ShowConnectionsView), cx));
    let in_terminal = ui.look(cx, |window, cx| gpui_kit::Focusable::focus_handle(tab.read(cx), cx).contains_focused(window, cx));
    assert!(!in_terminal, "the Connections page has the keyboard, not the terminal");
    ui.press(cx, "escape");
    cx.run_until_parked();
    assert!(tab.read_with(cx, |t, _| t.pending_confirm()).is_some(), "still asking");
    assert!(sent.borrow().is_empty(), "nothing sent: {:?}", sent.borrow());
}

#[gpui_kit::test]
fn running_something_else_leaves_the_question_as_not_run(cx: &mut TestAppContext) {
    let (ui, tab, sent, block) = question_open(cx);
    ui.act(cx, |window, cx| tab.update(cx, |t, cx| t.focus_prompt(window, cx)));
    // With a terminator, so Enter runs it (no completion list to accept).
    ui.type_text(cx, "select 9;");
    ui.press(cx, "enter");
    cx.run_until_parked();
    let prompt = tab.read_with(cx, |t, cx| t.input(cx));
    assert!(prompt.trim().is_empty(), "Enter ran what was typed (prompt left: {prompt:?}; running: {})", tab.read_with(cx, |t, _| t.is_running()));
    assert_eq!(tab.read_with(cx, |t, _| t.confirm_answer(block)), Some(jnana_terminal::ConfirmAnswer::Esc));
    assert_eq!(tab.read_with(cx, |t, _| t.confirm_by(block)), Some(jnana_terminal::ConfirmBy::OtherRun));
    assert!(!drop_sent(&sent), "the DROP never ran: {:?}", sent.borrow());
}

#[gpui_kit::test]
fn enter_in_an_empty_prompt_leaves_the_question_open(cx: &mut TestAppContext) {
    let (ui, tab, sent, _) = question_open(cx);
    ui.act(cx, |window, cx| tab.update(cx, |t, cx| t.focus_prompt(window, cx)));
    ui.press(cx, "enter");
    ui.press(cx, "secondary-enter");
    cx.run_until_parked();
    assert!(tab.read_with(cx, |t, _| t.pending_confirm()).is_some(), "still asking");
    assert!(sent.borrow().is_empty(), "nothing ran: {:?}", sent.borrow());
}

#[gpui_kit::test]
fn clicking_run_anyway_runs_it_by_click(cx: &mut TestAppContext) {
    let (ui, tab, sent, block) = question_open(cx);
    ui.click(cx, "terminal-confirm-run");
    cx.run_until_parked();
    assert_eq!(tab.read_with(cx, |t, _| t.confirm_answer(block)), Some(jnana_terminal::ConfirmAnswer::RunAnyway));
    assert_eq!(tab.read_with(cx, |t, _| t.confirm_by(block)), Some(jnana_terminal::ConfirmBy::Click));
    assert!(drop_sent(&sent), "Run anyway ran the DROP: {:?}", sent.borrow());
}

/// A second saved connection, not open.
fn add_connection(cx: &mut TestAppContext, name: &str) -> uuid::Uuid {
    let id = uuid::Uuid::new_v4();
    cx.update(|cx| {
        let mut p = jnana_db::ConnectionProfile::new(jnana_db::Engine::Postgres);
        p.id = id;
        p.name = name.into();
        p.host = "127.0.0.1".into();
        p.port = 1;
        p.database = "orcl".into();
        jnana_connections::ProfileStore::global(cx).update(cx, |s, cx| s.save(p, cx));
    });
    id
}

/// QA Run 12, item 4: an agent's new terminal on another connection opens
/// behind, whether that connection wasn't open or was open behind, and
/// stays behind when it connects after the call. The user's front
/// connection and tab stay as they were.
#[gpui_kit::test]
fn an_agents_terminal_on_another_connection_opens_behind(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let shop = profile().id;
    let front_tab = ui.front(cx);
    for open_first in [false, true] {
        let other = add_connection(cx, &format!("Orcl-{}", uuid::Uuid::new_v4().simple()));
        if open_first {
            // Open behind: opened, then the user went back to Shop.
            ui.act(cx, |window, cx| ui.workspace.update(cx, |ws, cx| ws.open_connection(other, window, cx)));
            ui.act(cx, |window, cx| ui.workspace.update(cx, |ws, cx| ws.open_connection(shop, window, cx)));
        }
        assert_eq!(ui.workspace.read_with(cx, |ws, _| ws.front_connection()), Some(shop));
        let mut opened = None;
        ui.act(cx, |window, cx| {
            opened = ui.workspace.update(cx, |ws, cx| ws.open_agent_terminal_for_test(other, "Qa32Bot", false, window, cx));
        });
        let tab = opened.expect("the agent's terminal opened");
        let behind = |cx: &mut TestAppContext, when: &str| {
            let (front, terminal) = ui.workspace.read_with(cx, |ws, _| (ws.front_connection(), ws.front_terminal()));
            assert_eq!(front, Some(shop), "{when} (open_first {open_first}): Shop stays the front connection");
            assert!(terminal.is_none(), "{when} (open_first {open_first}): no terminal comes to the front");
            assert_eq!(ui.front(cx), front_tab, "{when} (open_first {open_first}): Shop's tab stays in front");
            // QA Run 12 item 6: the registry (the status bar's engine, database
            // and user) points at the same front connection.
            let active = cx.update(|cx| jnana_connections::ConnectionRegistry::global(cx).read(cx).active());
            assert_eq!(active, Some(shop), "{when} (open_first {open_first}): the registry follows the front connection");
        };
        behind(cx, "right after the call");
        // The connection connects after the call.
        ui.act(cx, |_, cx| jnana_connections::ConnectionRegistry::global(cx).update(cx, |r, cx| r.simulate_session(other, cx)));
        behind(cx, "once it connected");
        // In its own connection, the agent's terminal is the one in front.
        ui.act(cx, |window, cx| ui.workspace.update(cx, |ws, cx| ws.open_connection(other, window, cx)));
        let shown = ui.workspace.read_with(cx, |ws, _| ws.front_terminal());
        assert_eq!(shown, Some(tab), "open_first {open_first}: switching there shows the agent's terminal");
        ui.act(cx, |window, cx| ui.workspace.update(cx, |ws, cx| ws.open_connection(shop, window, cx)));
    }
}

// ---------------------------------------------------------------------------
// Naming a terminal tab: the user's ways, and the agent's tool.
// ---------------------------------------------------------------------------

/// F2, the menu bar and the palette offer Rename; the given name shows,
/// survives a later terminal and the connection closing, and clearing it
/// brings Jnana's back.
#[gpui_kit::test]
fn a_terminal_is_renamed_like_a_query_tab_and_keeps_the_name(cx: &mut TestAppContext) {
    use jnana_ui::actions::RenameTab;
    let ui = boot(cx);
    let id = profile().id;
    let tab = open_simulated(&ui, cx);
    assert!(ui.look(cx, |window, cx| window.is_action_available(&RenameTab, cx)), "menu bar");
    ui.press(cx, "secondary-k");
    ui.type_text(cx, "Rename tab");
    ui.look(cx, |w, _| assert!(has_visible_label(w, "Rename tab\u{2026}"), "palette"));
    ui.press(cx, "escape");

    // F2 from the prompt, which has the keyboard.
    ui.press(cx, "f2");
    ui.type_text(cx, "  Nightly check ");
    ui.press(cx, "enter");
    assert_eq!(titles(&ui, cx), vec!["Nightly check"]);
    ui.look(cx, |w, _| assert!(has_visible_label(w, "Nightly check"), "on its tab"));
    ui.press(cx, "ctrl-`");
    assert_eq!(titles(&ui, cx), vec!["Nightly check", "Terminal 2"], "Jnana goes on naming the others only");

    ui.act(cx, |window, cx| ui.workspace.update(cx, |ws, cx| ws.request_close_connection(id, window, cx)));
    ui.confirm_close(cx);
    ui.act(cx, |window, cx| ui.workspace.update(cx, |ws, cx| ws.open_connection(id, window, cx)));
    assert_eq!(titles(&ui, cx), vec!["Nightly check", "Terminal 2"], "kept with the terminal");

    // The tab's own menu; an empty name goes back to Jnana's.
    let restored = terminals(&ui, cx)[0].clone();
    ui.click_label(cx, "Nightly check");
    assert_eq!(front_terminal(&ui, cx), Some(restored.clone()));
    ui.click(cx, gpui_kit::ElementId::from(("tab-menu", restored.entity_id().as_u64())));
    ui.click_label(cx, "Rename\u{2026}");
    ui.press(cx, "backspace");
    ui.press(cx, "enter");
    assert_eq!(titles(&ui, cx), vec!["Terminal", "Terminal 2"]);
    drop(tab);
}

const NAMER: &str = "Claude Code";

fn tool(ui: &Ui, cx: &mut TestAppContext, name: &str, args: serde_json::Value) -> serde_json::Value {
    let (window, workspace) = (ui.window, ui.workspace.clone());
    let task = cx.update(|cx| jnana::agents::call_tool_for_test(window, workspace, name, args, cx));
    let done: Rc<std::cell::RefCell<Option<serde_json::Value>>> = Rc::default();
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
        cx.executor().advance_clock(std::time::Duration::from_millis(50));
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    panic!("{name} didn't answer");
}

/// `NAMER`'s session, its client connected, with a terminal of its own.
fn namer_with_terminal(ui: &Ui, cx: &mut TestAppContext) -> Entity<TerminalTab> {
    let id = profile().id;
    cx.update(|cx| jnana_connections::ConnectionRegistry::global(cx).update(cx, |r, cx| r.simulate_session(id, cx)));
    let tab = open_simulated(ui, cx);
    cx.update(|cx| {
        jnana::agents::hold_for_test(NAMER, id, cx);
        jnana::agents::connect_for_test(NAMER, cx);
        jnana::agents::give_terminal_for_test(&tab, cx);
    });
    cx.run_until_parked();
    tab
}

fn name_it(ui: &Ui, cx: &mut TestAppContext, tab: &Entity<TerminalTab>) {
    let args = serde_json::json!({ "terminal": tab.entity_id().as_u64(), "name": "Stuck orders", "reason": "Say what it watches" });
    let out = tool(ui, cx, "rename_terminal", args);
    assert_eq!(out["status"], "renamed", "{out}");
}

/// The agent says goodbye, and a new session of the same program asks for a
/// terminal: it is handed the one left there.
fn handed_on(ui: &Ui, cx: &mut TestAppContext) -> serde_json::Value {
    let id = profile().id;
    cx.update(jnana::agents::goodbye_for_test);
    cx.update(|cx| {
        jnana::agents::hold_for_test(NAMER, id, cx);
        jnana::agents::connect_for_test(NAMER, cx);
    });
    let out = tool(ui, cx, "open_terminal", serde_json::json!({ "connection": PROFILE_NAME, "reason": "Look", "wait_ms": 100 }));
    assert_eq!(out["adopted"], true, "{out}");
    out
}

#[gpui_kit::test]
fn an_agents_name_ends_when_its_terminal_passes_to_another_agent(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let tab = namer_with_terminal(&ui, cx);
    name_it(&ui, cx, &tab);
    let out = handed_on(&ui, cx);
    assert!(tab.read_with(cx, |t, _| t.given_name().is_none()), "{out}");
    assert_ne!(out["terminal"], "Stuck orders", "{out}");
}

#[gpui_kit::test]
fn a_name_the_user_gave_stays_when_its_terminal_passes_on(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let tab = namer_with_terminal(&ui, cx);
    ui.act(cx, |_, cx| tab.update(cx, |t, cx| t.set_given_name("My check", None, cx)));
    let out = handed_on(&ui, cx);
    assert_eq!(tab.read_with(cx, |t, _| t.title().to_string()), "My check", "{out}");
}

#[gpui_kit::test]
fn an_agent_resuming_its_session_keeps_the_name_it_gave(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let tab = namer_with_terminal(&ui, cx);
    name_it(&ui, cx, &tab);
    let session = tool(&ui, cx, "list_tabs", serde_json::json!({}))["session"].clone();
    cx.update(jnana::agents::leave_for_test);
    let out = tool(&ui, cx, "resume", serde_json::json!({ "session": session }));
    assert_eq!(tab.read_with(cx, |t, _| t.title().to_string()), "Stuck orders", "{out}");
}

#[gpui_kit::test]
fn an_agent_names_its_own_terminal_and_never_the_users_name(cx: &mut TestAppContext) {
    use serde_json::json;
    let ui = boot(cx);
    let id = profile().id;
    let own = open_simulated(&ui, cx);
    cx.update(|cx| {
        jnana::agents::hold_for_test(NAMER, id, cx);
        jnana::agents::register_name_for_test("RaviBot", cx);
        jnana::agents::give_terminal_for_test(&own, cx);
    });
    let users = open_simulated(&ui, cx);
    let rename = |ui: &Ui, cx: &mut TestAppContext, tab: &Entity<TerminalTab>, name: &str| {
        tool(ui, cx, "rename_terminal", json!({ "terminal": tab.entity_id().as_u64(), "name": name, "reason": "Say what it watches" }))
    };

    let out = rename(&ui, cx, &own, "Stuck orders");
    assert_eq!((out["status"].as_str(), out["to"].as_str()), (Some("renamed"), Some("Stuck orders")), "{out}");
    assert_eq!(own.read_with(cx, |t, _| t.title().to_string()), "Stuck orders");
    assert_eq!(front_terminal(&ui, cx), Some(users.clone()), "the front stays the user's");
    let steps = cx.update(|cx| jnana::agent_steps::AgentSteps::global(cx).read(cx).entries(id).to_vec());
    assert!(steps.iter().any(|e| e.title.ends_with("to “Stuck orders”") && e.reason == "Say what it watches"), "a step in Activity");

    let out = rename(&ui, cx, &users, "Mine now");
    assert_eq!(out["code"], "bad_args", "{out}");
    let taken = users.read_with(cx, |t, _| t.title().to_string());
    assert_eq!(rename(&ui, cx, &own, &taken)["code"], "bad_args", "another terminal's name");
    assert_eq!(rename(&ui, cx, &own, "  ")["code"], "bad_args", "no empty name");

    // Two of one name: a call by it reaches neither.
    ui.act(cx, |_, cx| users.update(cx, |t, cx| t.set_given_name("Stuck orders", None, cx)));
    let out = tool(&ui, cx, "read_terminal", json!({ "terminal": "Stuck orders" }));
    assert_eq!(out["code"], "bad_args", "{out}");

    ui.act(cx, |_, cx| own.update(cx, |t, cx| t.set_given_name("Ravi's", None, cx)));
    let out = rename(&ui, cx, &own, "Stuck orders again");
    assert_eq!(out["code"], "bad_args", "{out}");
    assert!(out["message"].as_str().is_some_and(|m| m.contains("the user named")), "{out}");
    assert_eq!(own.read_with(cx, |t, _| t.title().to_string()), "Ravi's");
}
