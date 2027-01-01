//! Headless tests of foreign keys over a table tab's rows (docs/PHASE33.md):
//! the header's words, the arrow of the pointed and the selected cell, the
//! line under the rows, the event raised, and the row that isn't there.
//!
//! Not here: reading and forgetting the keys (`jnana_connections::keys`), the
//! header component itself (`jnana_ui::system`).

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

use gpui_kit::component::WindowExt as _;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{AppContext as _, ElementId, Entity, Focusable as _, Modifiers, MouseButton, Pixels, Point, TestAppContext, VisualTestContext};
use jnana_db::{Engine, FakeMeta, ForeignKey, Gated};
use uuid::Uuid;

use super::super::test_support::{SimulatedRuns, failed, rows};
use super::super::{QueryTab, QueryTabEvent, TableTarget};
use super::setup;
use crate::table_query::StandInEdits;
use crate::{EmptyNote, FollowEvent};

fn key(from: &str, column: &str, to: &str) -> ForeignKey {
    ForeignKey {
        name: format!("{from}_{column}_{to}"),
        from: ("public".into(), from.into()),
        from_cols: vec![column.into()],
        to: ("public".into(), to.into()),
        to_cols: vec!["id".into()],
        on_delete: None,
    }
}

fn shop() -> Vec<ForeignKey> {
    vec![key("orders", "customer_id", "customers"), key("orders", "sold_by", "employees"), key("order_items", "order_id", "orders")]
}

const COLUMNS: &[(&str, &str)] = &[("id", "int8"), ("customer_id", "int8"), ("sold_by", "int4"), ("status", "text")];

fn two_orders() -> SimulatedRuns {
    Rc::new(|script: &str, _, _| {
        let held: &[&[Option<&str>]] = &[&[Some("5003"), Some("118"), Some("7"), Some("held")], &[Some("5009"), Some("204"), None, Some("held")]];
        Some(Gated::Ran(rows(0, script, COLUMNS, held, false)))
    })
}

struct Orders {
    tab: Entity<QueryTab>,
    fake: Arc<FakeMeta>,
    vcx: VisualTestContext,
    followed: Rc<RefCell<Vec<FollowEvent>>>,
}

/// A table tab on public.orders whose metadata answers `keys` once released.
fn orders(cx: &mut TestAppContext, keys: Vec<ForeignKey>, answer: SimulatedRuns) -> Orders {
    orders_on(cx, keys, answer, true)
}

/// [`orders`], with no connection to ask for the keys unless `connected`.
fn orders_on(cx: &mut TestAppContext, keys: Vec<ForeignKey>, answer: SimulatedRuns, connected: bool) -> Orders {
    setup(cx);
    cx.executor().allow_parking();
    let profile = jnana_db::ConnectionProfile::new(Engine::Postgres);
    let id: Uuid = profile.id;
    cx.update(|cx| jnana_connections::ProfileStore::global(cx).update(cx, |s, cx| s.insert_for_test(profile, cx)));
    let fake = cx.update(|cx| {
        jnana_connections::ConnectionRegistry::global(cx).update(cx, |r, cx| {
            r.simulate_session(id, cx);
            // Without a metadata lane there is nothing to ask, as when the
            // connection is gone; the fake then is one nothing holds.
            if connected { r.simulate_metadata(id) } else { Arc::new(FakeMeta::new()) }
        })
    });
    fake.set_foreign_keys(keys);
    let (handle, tab) = cx
        .update(|cx| {
            gpui_kit::open_window(Default::default(), cx, move |window, cx| {
                cx.new(|cx| {
                    let mut tab = QueryTab::new_table(id, TableTarget::new("public", "orders"), window, cx);
                    tab.simulate(answer);
                    tab
                })
            })
        })
        .expect("open the test window");
    let mut vcx = VisualTestContext::from_window(handle, cx);
    vcx.run_until_parked();
    frames(&mut vcx);
    Orders { tab, fake, vcx, followed: Rc::default() }
}

fn frames(vcx: &mut VisualTestContext) {
    for _ in 0..3 {
        vcx.update(|window, cx| window.render_frame(cx));
        vcx.run_until_parked();
    }
}

fn there(vcx: &mut VisualTestContext, id: &str) -> bool {
    let id = ElementId::Name(id.to_string().into());
    vcx.update(|window, _| window.try_find(id).is_some())
}

fn said(vcx: &mut VisualTestContext, id: &str) -> String {
    let id = ElementId::Name(id.to_string().into());
    vcx.update(|window, _| {
        let found = window.find(id);
        found.label().or_else(|| found.value()).unwrap_or_default().to_string()
    })
}

fn middle(vcx: &mut VisualTestContext, id: &str) -> Point<Pixels> {
    let id = ElementId::Name(id.to_string().into());
    vcx.update(|window, _| window.find(id).bounds().center())
}

/// The cells that have an arrow or ⌄, as (row, table column).
fn ways(vcx: &mut VisualTestContext) -> Vec<(usize, usize)> {
    let cells = (0..2).flat_map(|r| (1..5).map(move |c| (r, c)));
    cells.filter(|(r, c)| there(vcx, &format!("follow-{r}-{c}"))).collect()
}

/// Whether the line under the rows says `words`.
fn line_says(vcx: &mut VisualTestContext, words: &str) -> bool {
    vcx.update(|window, cx| {
        window.render_frame(cx);
        window.within("paging").elements().iter().any(|e| e.label().is_some_and(|l| l.contains(words)) || e.value().is_some_and(|v| v.contains(words)))
    })
}

impl Orders {
    /// Lets the keys answer and waits for the header's words.
    fn keys_arrive(&mut self) {
        self.fake.release();
        let until = Instant::now() + Duration::from_secs(5);
        while !there(&mut self.vcx, "th-1-customer_id-points-to") {
            assert!(Instant::now() < until, "timed out waiting for the keys");
            std::thread::sleep(Duration::from_millis(5));
            frames(&mut self.vcx);
        }
    }

    /// As following will: hears what is raised.
    fn listen(&mut self) {
        let heard = self.followed.clone();
        let controls = self.tab.read_with(&self.vcx, |t, _| t.results_controls().clone());
        controls.update(&mut self.vcx, |c, cx| c.set_follow_handler(Some(Rc::new(move |event, _, _| heard.borrow_mut().push(event))), cx));
        frames(&mut self.vcx);
    }

    fn click(&mut self, id: &str) {
        let at = middle(&mut self.vcx, id);
        self.vcx.simulate_click(at, Modifiers::default());
        frames(&mut self.vcx);
    }

    fn point(&mut self, id: &str) {
        let at = middle(&mut self.vcx, id);
        self.vcx.simulate_mouse_move(at, None, Modifiers::default());
        frames(&mut self.vcx);
    }

    fn selected(&mut self) -> Option<(usize, usize)> {
        let grid = self.tab.read_with(&self.vcx, |t, _| t.shown_results()).expect("a grid");
        grid.read_with(&self.vcx, |t, _| t.selected_cell())
    }

    /// The values and "new tab" of each follow raised.
    fn raised(&self) -> Vec<(Vec<String>, bool)> {
        let followed = self.followed.borrow();
        followed
            .iter()
            .filter_map(|e| match e {
                FollowEvent::Cell(f) => Some((f.out.iter().flat_map(|k| k.values.clone()).collect(), f.new_tab)),
                FollowEvent::Back => None,
            })
            .collect()
    }
}

#[gpui_kit::test]
fn keys_that_arrive_late_name_the_header_and_move_no_column(cx: &mut TestAppContext) {
    let mut t = orders(cx, shop(), two_orders());
    assert!(!there(&mut t.vcx, "th-1-customer_id-points-to"), "not read yet");
    let columns = |vcx: &mut VisualTestContext| vcx.update(|window, _| (0..5usize).map(|c| window.find(("col-header", c)).bounds()).collect::<Vec<_>>());
    let before = columns(&mut t.vcx);
    t.keys_arrive();
    assert_eq!(said(&mut t.vcx, "th-1-customer_id-points-to"), "customer_id points to customers.id");
    assert!(!there(&mut t.vcx, "th-3-status-points-to"), "status is no key");
    assert_eq!(columns(&mut t.vcx), before);
    assert_eq!(t.fake.started().iter().filter(|s| s.starts_with("foreign keys")).count(), 1);
}

#[gpui_kit::test]
fn only_the_pointed_and_the_selected_cell_have_an_arrow_and_only_with_a_handler(cx: &mut TestAppContext) {
    let mut t = orders(cx, shop(), two_orders());
    t.keys_arrive();
    // With nobody to follow: no arrow, no key named.
    let controls = t.tab.read_with(&t.vcx, |t, _| t.results_controls().clone());
    controls.update(&mut t.vcx, |c, cx| c.set_follow_handler(None, cx));
    frames(&mut t.vcx);
    t.click("table-cell-0:2");
    t.point("table-cell-1:2");
    assert_eq!(ways(&mut t.vcx), []);
    assert!(!line_says(&mut t.vcx, "customers id"));

    t.listen();
    t.point("table-cell-1:1");
    assert_eq!(ways(&mut t.vcx), [(0, 2), (1, 1)], "the selected cell and the pointed one");
    assert_eq!(said(&mut t.vcx, "follow-0-2"), "Go to customers id = 118");
    assert_eq!(said(&mut t.vcx, "follow-1-1"), "Rows that point to 5009…");
    assert!(line_says(&mut t.vcx, "customers id = 118"));
    // A click elsewhere selects, as ever, and follows nothing.
    t.click("table-cell-0:4");
    assert_eq!(t.selected(), Some((0, 4)));
    assert_eq!(ways(&mut t.vcx), []);
    assert_eq!(t.raised(), []);
    t.click("table-cell-0:1");
    assert!(line_says(&mut t.vcx, "rows that point here"));
}

#[gpui_kit::test]
fn the_arrow_raises_a_follow_and_shift_leaves_it_to_picking_rows(cx: &mut TestAppContext) {
    let mut t = orders(cx, shop(), two_orders());
    t.keys_arrive();
    t.listen();
    t.point("table-cell-0:2");
    t.click("follow-0-2");
    assert_eq!(t.raised(), [(vec!["118".to_string()], false)]);
    let at = middle(&mut t.vcx, "follow-0-2");
    t.vcx.simulate_mouse_down(at, MouseButton::Middle, Modifiers::default());
    t.vcx.simulate_mouse_up(at, MouseButton::Middle, Modifiers::default());
    frames(&mut t.vcx);
    assert_eq!(t.raised().last(), Some(&(vec!["118".to_string()], true)));
    t.vcx.simulate_click(at, Modifiers { shift: true, ..Default::default() });
    frames(&mut t.vcx);
    assert_eq!(t.raised().len(), 2, "⇧ picks rows");
}

#[gpui_kit::test]
fn a_null_in_a_key_points_to_no_row(cx: &mut TestAppContext) {
    let mut t = orders(cx, shop(), two_orders());
    t.keys_arrive();
    t.listen();
    t.click("table-cell-1:3");
    assert_eq!(t.selected(), Some((1, 3)));
    assert!(!there(&mut t.vcx, "follow-1-3"));
    assert!(line_says(&mut t.vcx, "NULL points to no row"));
}

#[gpui_kit::test]
fn two_keys_on_one_column_count_their_tables(cx: &mut TestAppContext) {
    let both = vec![key("orders", "customer_id", "customers"), key("orders", "customer_id", "accounts")];
    let mut t = orders(cx, both, two_orders());
    t.keys_arrive();
    t.listen();
    assert_eq!(said(&mut t.vcx, "th-1-customer_id-points-to"), "customer_id points to customers.id and accounts.id");
    t.click("table-cell-0:2");
    assert_eq!(said(&mut t.vcx, "follow-0-2"), "Where 118 leads…");
    assert!(line_says(&mut t.vcx, "where it leads"));
}

#[gpui_kit::test]
fn a_followed_row_that_is_not_there_says_so_and_offers_the_way_back(cx: &mut TestAppContext) {
    let none: SimulatedRuns = Rc::new(|script: &str, _, _| Some(Gated::Ran(rows(0, script, COLUMNS, &[], false))));
    let mut t = orders(cx, shop(), none);
    t.listen();
    let controls = t.tab.read_with(&t.vcx, |t, _| t.results_controls().clone());
    let note = EmptyNote::NoRow { table: "customers".into(), condition: "id = 118".into(), back: "orders".into(), uncommitted: false };
    controls.update(&mut t.vcx, |c, cx| {
        c.set_behind();
        c.set_landing(Some(note), cx);
    });
    t.tab.update_in(&mut t.vcx, |t, window, cx| t.run_table_query(window, cx));
    t.vcx.run_until_parked();
    frames(&mut t.vcx);
    let grid = t.tab.read_with(&t.vcx, |t, _| t.shown_results()).expect("a grid");
    let text = grid.read_with(&t.vcx, |g, _| g.delegate().empty_text());
    assert_eq!(text.title, "No customers row with id = 118");
    assert_eq!(text.line, "The orders row points to it. It may be deleted, or hidden from you.");
    t.click("empty-back");
    assert!(matches!(t.followed.borrow().as_slice(), [FollowEvent::Back]));
}

// ---------------------------------------------------------------------------
// Following
// ---------------------------------------------------------------------------

/// Answers each table's query with rows of its own.
fn shop_rows() -> SimulatedRuns {
    Rc::new(|script: &str, _, _| {
        let events = if script.contains("public.customers") {
            rows(0, script, &[("id", "int8"), ("name", "text")], &[&[Some("118"), Some("Asha")]], false)
        } else if script.contains("public.order_items") {
            rows(0, script, &[("order_id", "int8"), ("line_no", "int4")], &[&[Some("5003"), Some("1")]], false)
        } else {
            let held: &[&[Option<&str>]] = &[&[Some("5003"), Some("118"), Some("7"), Some("held")], &[Some("5009"), Some("204"), None, Some("held")]];
            rows(0, script, COLUMNS, held, false)
        };
        Some(Gated::Ran(events))
    })
}

const CUSTOMER_SQL: &str = "SELECT * FROM public.customers WHERE id = 118 LIMIT 1000;";

impl Orders {
    fn keys(&mut self, keys: &str) {
        self.vcx.simulate_keystrokes(keys);
        frames(&mut self.vcx);
    }

    fn sent(&self) -> Vec<String> {
        self.tab.read_with(&self.vcx, |t, _| t.run_requests().to_vec())
    }

    fn title(&self) -> String {
        self.tab.read_with(&self.vcx, |t, _| t.title().to_string())
    }

    /// Lets the metadata reads answer and waits for `id` to be drawn.
    fn wait_for(&mut self, id: &str) {
        self.fake.release();
        let until = Instant::now() + Duration::from_secs(5);
        while !there(&mut self.vcx, id) {
            assert!(Instant::now() < until, "timed out waiting for {id}");
            std::thread::sleep(Duration::from_millis(5));
            frames(&mut self.vcx);
        }
    }

    /// How many reads of foreign keys the server was asked for.
    fn key_reads(&self) -> usize {
        self.fake.started().iter().filter(|s| s.starts_with("foreign keys")).count()
    }

    /// Waits for read number `n` to answer, then makes sure no more follow.
    fn wait_for_reads(&mut self, n: usize) {
        let until = Instant::now() + Duration::from_secs(5);
        loop {
            let held = self.tab.read_with(&self.vcx, |t, cx| {
                let connection = t.connection(cx).expect("a connection");
                jnana_connections::ForeignKeys::global(cx).read(cx).out_of(connection, "public", "orders")
            });
            if self.key_reads() >= n && matches!(held, jnana_connections::Known::Known(_)) {
                break;
            }
            assert!(Instant::now() < until, "timed out waiting for read {n} of the keys");
            std::thread::sleep(Duration::from_millis(5));
            frames(&mut self.vcx);
        }
        for _ in 0..10 {
            std::thread::sleep(Duration::from_millis(5));
            frames(&mut self.vcx);
        }
        assert_eq!(self.key_reads(), n);
    }

    fn grid_has_keys(&mut self) -> bool {
        let grid = self.tab.read_with(&self.vcx, |t, _| t.shown_results()).expect("a grid");
        self.vcx.update(|window, cx| grid.read(cx).focus_handle(cx).is_focused(window))
    }

    fn notes(&mut self) -> usize {
        self.vcx.update(|window, cx| window.notifications(cx).len())
    }

    /// From the palette and the View menu: the action from the tab's focus.
    fn from_tab(&mut self) {
        let tab = self.tab.clone();
        self.vcx.update(|window, cx| tab.read(cx).focus_handle(cx).focus(window, cx));
        frames(&mut self.vcx);
        self.vcx.dispatch_action(jnana_ui::actions::FollowForeignKey);
        frames(&mut self.vcx);
    }
}

#[gpui_kit::test]
fn following_a_key_filters_the_table_and_selects_its_key_cell(cx: &mut TestAppContext) {
    let mut t = orders(cx, shop(), shop_rows());
    t.keys_arrive();
    t.click("table-cell-0:2");
    t.keys("alt-enter");
    assert_eq!(t.sent().last().map(String::as_str), Some(CUSTOMER_SQL));
    assert_eq!(t.title(), "orders › customers");
    assert_eq!(t.selected(), Some((0, 1)), "the first row's id");
    assert!(t.grid_has_keys(), "⌥↵ goes on from there");
    let recent = t.tab.update(&mut t.vcx, |t, cx| {
        let key = crate::views::table_key(t.connection(cx).expect("a connection"), "public", "customers");
        crate::views::listed(&key, cx).len()
    });
    assert_eq!(recent, 0, "a landing is no recent view");
}

#[gpui_kit::test]
fn a_follow_pressed_before_the_keys_are_read_is_done_when_they_are(cx: &mut TestAppContext) {
    let mut t = orders(cx, shop(), shop_rows());
    // The rows are in and the keys are not: the press is kept, not answered
    // with "nothing to follow".
    t.click("table-cell-0:2");
    let sent = t.sent().len();
    t.keys("alt-enter");
    assert_eq!((t.sent().len(), t.notes()), (sent, 0));
    t.fake.release();
    let until = Instant::now() + Duration::from_secs(5);
    while t.sent().len() == sent {
        assert!(Instant::now() < until, "the follow was lost");
        std::thread::sleep(Duration::from_millis(5));
        frames(&mut t.vcx);
    }
    assert_eq!(t.sent().last().map(String::as_str), Some(CUSTOMER_SQL));
    assert_eq!(t.title(), "orders › customers");
    assert!(t.grid_has_keys(), "the keyboard is in the landing's grid, once drawn");
    // Back and forward, each as soon as the one before is done.
    t.tab.update_in(&mut t.vcx, |tab, window, cx| {
        assert!(tab.step_back(window, cx));
        assert!(tab.step_forward(window, cx));
        assert!(tab.step_back(window, cx));
    });
    frames(&mut t.vcx);
    assert_eq!(t.title(), "orders");
}

/// With no connection the keys were never read: a press says so, never that
/// the cell leads nowhere.
#[gpui_kit::test]
fn a_press_with_no_connection_says_the_keys_were_not_read(cx: &mut TestAppContext) {
    let mut t = orders_on(cx, shop(), shop_rows(), false);
    t.click("table-cell-0:4");
    t.keys("alt-enter");
    assert!(there(&mut t.vcx, "follow-failed-error-body"), "the menu at the cell says why");
    assert_eq!(said(&mut t.vcx, "follow-failed-error-body"), "Not connected: the keys weren’t read.");
    assert_eq!(t.notes(), 0, "not \"Nothing to follow from this cell\"");
}

#[gpui_kit::test]
fn the_command_follows_from_the_tab_s_focus_or_says_why_not(cx: &mut TestAppContext) {
    let mut t = orders(cx, shop(), shop_rows());
    t.keys_arrive();
    let sent = t.sent().len();
    t.from_tab();
    assert_eq!((t.sent().len(), t.notes()), (sent, 1), "no cell is selected, and it says so");
    t.click("table-cell-0:2");
    t.from_tab();
    assert_eq!(t.sent().last().map(String::as_str), Some(CUSTOMER_SQL));
    assert!(t.grid_has_keys(), "the keyboard is in the landing's grid");
}

#[gpui_kit::test]
fn a_new_tab_is_asked_of_the_app_when_wanted_or_when_changes_are_open(cx: &mut TestAppContext) {
    let mut t = orders(cx, shop(), shop_rows());
    t.keys_arrive();
    let asked: Rc<RefCell<Vec<(String, bool)>>> = Rc::default();
    let heard = asked.clone();
    let tab = t.tab.clone();
    let _subscription = t.vcx.update(|_, cx| {
        cx.subscribe(&tab, move |_, event: &QueryTabEvent, _| {
            if let QueryTabEvent::OpenFollowed { target, note, .. } = event {
                let uncommitted = matches!(note, Some(EmptyNote::NoRow { uncommitted: true, .. }));
                heard.borrow_mut().push((target.name().to_string(), uncommitted));
            }
        })
    });
    t.click("table-cell-0:2");
    let sent = t.sent().len();
    t.keys("alt-shift-enter");
    assert_eq!(asked.borrow().as_slice(), [("customers".to_string(), false)]);

    let controls = t.tab.read_with(&t.vcx, |t, _| t.results_controls().clone());
    controls.update_in(&mut t.vcx, |c, window, cx| {
        c.set_edit_stand_in_for_test(&StandInEdits::default());
        c.edit_for_test(vec!["id".into()], window, cx);
    });
    controls.update(&mut t.vcx, |c, cx| c.set_cell_for_test(0, 3, "paid", cx));
    frames(&mut t.vcx);
    assert!(t.tab.read_with(&t.vcx, |t, cx| t.has_unapplied_edits(cx)), "a change is open");
    // Edit mode puts the ticks before the columns, and the selection stays on
    // customer_id. (A second click on it would pick the row.)
    assert_eq!(t.selected(), Some((0, 3)));
    t.keys("alt-enter");
    assert_eq!(asked.borrow().as_slice(), [("customers".to_string(), false), ("customers".to_string(), true)]);
    assert_eq!((t.sent().len(), t.title().as_str()), (sent, "orders"), "this tab stays, with its changes");
}

#[gpui_kit::test]
fn nothing_follows_from_a_null_or_from_a_cell_typed_into(cx: &mut TestAppContext) {
    let mut t = orders(cx, shop(), shop_rows());
    t.keys_arrive();
    let sent = t.sent().len();
    t.click("table-cell-1:3");
    t.keys("alt-enter");
    assert!(!there(&mut t.vcx, "follow-menu"), "NULL points to no row");
    let controls = t.tab.read_with(&t.vcx, |t, _| t.results_controls().clone());
    controls.update_in(&mut t.vcx, |c, window, cx| c.edit_for_test(vec!["id".into()], window, cx));
    frames(&mut t.vcx);
    // Edit mode puts the ticks before the columns: customer_id is column 3.
    t.click("table-cell-0:3");
    t.keys("enter");
    assert!(there(&mut t.vcx, "open-cell"));
    t.keys("alt-enter");
    assert!(!there(&mut t.vcx, "follow-menu"), "the key is the field's");
    assert_eq!((t.sent().len(), t.title().as_str()), (sent, "orders"));
}

#[gpui_kit::test]
fn a_cell_left_open_without_the_keyboard_is_settled_and_followed_from(cx: &mut TestAppContext) {
    let mut t = orders(cx, shop(), shop_rows());
    t.keys_arrive();
    t.vcx.deactivate_window();
    let controls = t.tab.read_with(&t.vcx, |t, _| t.results_controls().clone());
    controls.update_in(&mut t.vcx, |c, window, cx| c.edit_for_test(vec!["id".into()], window, cx));
    frames(&mut t.vcx);
    t.click("table-cell-0:3");
    t.keys("enter");
    assert!(there(&mut t.vcx, "open-cell"));
    let grid = t.tab.read_with(&t.vcx, |t, _| t.shown_results()).expect("a grid");
    t.vcx.update(|window, cx| grid.focus_handle(cx).focus(window, cx));
    frames(&mut t.vcx);
    t.keys("alt-enter");
    assert_eq!(t.sent().last().map(String::as_str), Some(CUSTOMER_SQL), "nothing was typed: this tab follows");
}

#[gpui_kit::test]
fn a_key_of_two_columns_filters_both_and_a_null_among_them_follows_nothing(cx: &mut TestAppContext) {
    let mut both = key("orders", "customer_id", "accounts");
    both.from_cols = vec!["customer_id".into(), "sold_by".into()];
    both.to_cols = vec!["a".into(), "b".into()];
    let mut t = orders(cx, vec![both], shop_rows());
    t.wait_for("th-1-customer_id-points-to");
    let sent = t.sent().len();
    t.click("table-cell-1:2");
    t.keys("alt-enter");
    assert_eq!(t.sent().len(), sent, "sold_by is NULL there");
    t.click("table-cell-0:2");
    t.keys("alt-enter");
    let sql = t.sent().last().cloned().expect("sent");
    assert!(sql.contains("public.accounts") && sql.contains("a = 118") && sql.contains("b = 7"), "{sql}");
}

#[gpui_kit::test]
fn another_cell_opens_the_menu_and_a_line_of_it_is_followed(cx: &mut TestAppContext) {
    let mut t = orders(cx, shop(), shop_rows());
    t.keys_arrive();
    t.click("table-cell-0:4");
    t.keys("alt-enter");
    t.wait_for("follow-line-2");
    assert_eq!(said(&mut t.vcx, "follow-line-0"), "customers id = 118");
    assert_eq!(said(&mut t.vcx, "follow-line-1"), "employees id = 7");
    assert_eq!(said(&mut t.vcx, "follow-line-2"), "order_items by order_id");
    t.click("follow-line-2");
    assert_eq!(t.sent().last().map(String::as_str), Some("SELECT * FROM public.order_items WHERE order_id = 5003 LIMIT 1000;"));
    assert!(!there(&mut t.vcx, "follow-menu"));
}

#[gpui_kit::test]
fn two_keys_on_one_column_open_the_menu(cx: &mut TestAppContext) {
    let both = vec![key("orders", "customer_id", "customers"), key("orders", "customer_id", "accounts")];
    let mut t = orders(cx, both, shop_rows());
    t.keys_arrive();
    let sent = t.sent().len();
    t.click("table-cell-0:2");
    t.keys("alt-enter");
    t.wait_for("follow-line-1");
    assert_eq!(t.sent().len(), sent, "the menu chooses");
}

#[gpui_kit::test]
fn a_table_with_no_keys_says_so(cx: &mut TestAppContext) {
    let mut t = orders(cx, Vec::new(), shop_rows());
    t.click("table-cell-0:4");
    t.keys("alt-enter");
    t.wait_for("follow-none-title");
}

#[gpui_kit::test]
fn a_failed_read_of_the_keys_says_why_never_none(cx: &mut TestAppContext) {
    let mut t = orders(cx, shop(), shop_rows());
    t.fake.fail_foreign_keys(Some("permission denied for pg_constraint"));
    t.click("table-cell-0:4");
    t.keys("alt-enter");
    t.wait_for("follow-failed-error-body");
    assert!(!there(&mut t.vcx, "follow-none-title"), "never \"none\"");
}

/// A press kept while the keys are read never reads them again when that
/// read fails; a new press reads them once more.
#[gpui_kit::test]
fn one_press_reads_keys_that_fail_once(cx: &mut TestAppContext) {
    let mut t = orders(cx, shop(), shop_rows());
    t.fake.fail_foreign_keys(Some("permission denied for pg_constraint"));
    // Reads answer as soon as they are asked.
    t.fake.release();
    let until = Instant::now() + Duration::from_secs(5);
    while t.key_reads() == 0 {
        assert!(Instant::now() < until, "the rows' keys were never asked for");
        std::thread::sleep(Duration::from_millis(5));
        frames(&mut t.vcx);
    }
    let settle = |t: &mut Orders| {
        for _ in 0..20 {
            std::thread::sleep(Duration::from_millis(5));
            frames(&mut t.vcx);
        }
    };
    settle(&mut t);
    let before = t.key_reads();
    t.click("table-cell-0:4");
    t.keys("alt-enter");
    t.wait_for("follow-failed-error-body");
    settle(&mut t);
    assert_eq!(t.key_reads(), before + 1, "one press, one read");
}

#[gpui_kit::test]
fn a_follow_to_a_missing_table_reads_the_keys_again_once(cx: &mut TestAppContext) {
    let answer: SimulatedRuns = Rc::new(move |script: &str, base, confirmed| {
        if script.contains("public.customers") {
            Some(Gated::Ran(failed(0, script, "ERROR 42P01: relation \"public.customers\" does not exist")))
        } else {
            shop_rows()(script, base, confirmed)
        }
    });
    let mut t = orders(cx, shop(), answer);
    t.keys_arrive();
    assert_eq!(t.key_reads(), 1);
    // Each failure forgets the keys, and the table left behind, whose rows
    // are on the trail, has them read again: once, not in a loop.
    // Back again, the cell is still selected and the keyboard in the grid.
    t.click("table-cell-0:2");
    for reads in [2, 3] {
        t.keys("alt-enter");
        assert_eq!(t.title(), "orders › customers");
        t.wait_for_reads(reads);
        t.tab.update_in(&mut t.vcx, |t, window, cx| t.step_back(window, cx));
        frames(&mut t.vcx);
    }
}
