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

use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{AppContext as _, ElementId, Entity, Modifiers, MouseButton, Pixels, Point, TestAppContext, VisualTestContext};
use jnana_db::{Engine, FakeMeta, ForeignKey, Gated};
use uuid::Uuid;

use super::super::test_support::{SimulatedRuns, rows};
use super::super::{QueryTab, TableTarget};
use super::setup;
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
    setup(cx);
    cx.executor().allow_parking();
    let profile = jnana_db::ConnectionProfile::new(Engine::Postgres);
    let id: Uuid = profile.id;
    cx.update(|cx| jnana_connections::ProfileStore::global(cx).update(cx, |s, cx| s.insert_for_test(profile, cx)));
    let fake = cx.update(|cx| {
        jnana_connections::ConnectionRegistry::global(cx).update(cx, |r, cx| {
            r.simulate_session(id, cx);
            r.simulate_metadata(id)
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
    vcx.update(|window, _| window.find(id).label().unwrap_or_default().to_string())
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
    // Nothing follows yet: no arrow, no key named.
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
    controls.update(&mut t.vcx, |c, cx| c.set_landing(Some(note), cx));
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
