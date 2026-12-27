//! SchemaMap: one table as an isometric block in the middle of a grid, and the
//! tables it is related to around it (board `schema-map`, phase 34, an
//! experiment). Its name and a summary are on the top face, a layer for each
//! column goes round the two side faces, the name on the left one and the type
//! on the right one. Related tables are blocks of the same make with a few of
//! their columns. The grid's plane cuts every block at half its height, and
//! the lines between tables lie in that plane. Tables it points to stand on
//! the right, tables that point to it on the left, so every line runs from left
//! to right; a line has the colour of the key this table has in it.
//!
//! What it does by itself: the pointer on a column lights its row and says it
//! in full under the map; a click or Space chooses a related table, whose
//! line and key columns then stand out (a double click or Enter opens it, by
//! the owner's `on_open`); the columns of a tall table move through the plane
//! by wheel or keys, and choosing a relation brings its key column to it. Both
//! start from what the builders say and are kept while the map is drawn. The
//! wheel scrolls the columns only after the pointer has moved onto them, so a
//! page moving under a still pointer goes on moving.
//!
//! One canvas draws it; only what can be reached (the columns, each related
//! table) is an element over it, named for a screen reader.
//!
//! - `plan`: where everything stands.
//! - `paint`: how it is drawn.
//! - `lettering`: words that follow a sloping face.
//!
//! Not here: the same content as a list (`ListRow` under `SectionHeader`), the
//! tab around it, reading keys, and opening another table (the owner's).

mod lettering;
mod paint;
mod plan;

use std::rc::Rc;

use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::{ActiveTheme as _, h_flex, v_flex};
use gpui_kit::{
    AnyElement, App, ClickEvent, Context, FocusHandle, HitboxBehavior, InteractiveElement as _, IntoElement, MouseMoveEvent, ParentElement as _, RenderOnce, Role,
    SharedString, StatefulInteractiveElement as _, Styled as _, Window, canvas, div, prelude::FluentBuilder as _, rems,
};

use crate::system::words;
use paint::Marked;
use plan::{ALL_COLUMNS, LAYER, Plan, Pointed, WINDOW, placed, window_of};

/// Which way a relation points.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Side {
    /// This table points to the other.
    Out,
    /// The other points to this table.
    In,
}

impl Side {
    /// The key's column in the table on show.
    fn here(self, key: &MapKey) -> &SharedString {
        match self {
            Side::Out => &key.from,
            Side::In => &key.to,
        }
    }

    /// The key's column in the related table.
    fn there(self, key: &MapKey) -> &SharedString {
        match self {
            Side::Out => &key.to,
            Side::In => &key.from,
        }
    }
}

/// A foreign key.
#[derive(Clone)]
struct MapKey {
    /// The column that holds it.
    from: SharedString,
    /// The column it points to.
    to: SharedString,
}

/// One column of a table.
#[derive(Clone)]
pub struct MapColumn {
    name: SharedString,
    type_name: SharedString,
    primary: bool,
    foreign: bool,
}

impl MapColumn {
    pub fn new(name: impl Into<SharedString>, type_name: impl Into<SharedString>) -> Self {
        Self { name: name.into(), type_name: type_name.into(), primary: false, foreign: false }
    }

    /// Holds a foreign key. Only needed for one to a table that is not on the
    /// map; the map knows its own relations.
    pub fn foreign(mut self) -> Self {
        self.foreign = true;
        self
    }

    /// Part of the primary key.
    pub fn primary(mut self) -> Self {
        self.primary = true;
        self
    }
}

/// A related table and the keys between the two.
#[derive(Clone)]
pub struct MapRelation {
    table: SharedString,
    columns: Vec<MapColumn>,
    keys: Vec<MapKey>,
}

impl MapRelation {
    pub fn new(table: impl Into<SharedString>) -> Self {
        Self { table: table.into(), columns: Vec::new(), keys: Vec::new() }
    }

    /// All its columns, in its order: the map shows the keys and the first of
    /// the others, and says how many more there are.
    pub fn columns(mut self, columns: impl IntoIterator<Item = MapColumn>) -> Self {
        self.columns.extend(columns);
        self
    }

    /// A foreign key: the column that holds it and the column it points to. A
    /// key of several columns names them all: "order_id, line_no".
    pub fn key(mut self, from: impl Into<SharedString>, to: impl Into<SharedString>) -> Self {
        self.keys.push(MapKey { from: from.into(), to: to.into() });
        self
    }
}

/// The columns a key names.
fn column_names(names: &str) -> impl Iterator<Item = &str> {
    names.split(',').map(str::trim)
}

type OnOpen = Rc<dyn Fn(&SharedString, &mut Window, &mut App)>;
type OnMore = Rc<dyn Fn(Side, &mut Window, &mut App)>;

/// What a map keeps while it is drawn.
struct Held {
    /// The first column in sight.
    top: usize,
    /// The part of a layer the wheel has turned and not yet scrolled.
    rest: f32,
    chosen: Option<(Side, usize)>,
    pointed: Option<Pointed>,
    /// The pointer moved onto the stack and is still there.
    over: bool,
    focus: FocusHandle,
}

impl Held {
    /// Scrolls by `by` layers, inside `total` columns.
    fn scroll(&mut self, by: isize, total: usize, cx: &mut Context<Self>) {
        let last = total.saturating_sub(WINDOW);
        let top = self.top.min(last).saturating_add_signed(by).min(last);
        if top != self.top {
            self.top = top;
            cx.notify();
        }
    }

    /// The wheel turned by `by` layers (up is positive).
    fn turn(&mut self, by: f32, total: usize, cx: &mut Context<Self>) {
        self.rest -= by;
        let whole = self.rest.trunc();
        self.rest -= whole;
        self.scroll(whole as isize, total, cx);
    }
}

#[derive(IntoElement)]
pub struct SchemaMap {
    id: SharedString,
    table: SharedString,
    columns: Vec<MapColumn>,
    out: Vec<MapRelation>,
    into: Vec<MapRelation>,
    /// Keys that point to the table itself.
    itself: Vec<MapKey>,
    first: usize,
    chosen: Option<SharedString>,
    on_open: Option<OnOpen>,
    on_more: Option<OnMore>,
}

impl SchemaMap {
    /// `id` is unique per map: the stack is `{id}-columns`, a related table
    /// `{id}-out-{n}` or `{id}-in-{n}`, the rest of a side `{id}-out-more` or
    /// `{id}-in-more`; under the map, `{id}-said` is the relation chosen and
    /// `{id}-pointed` the column under the pointer.
    pub fn new(id: impl Into<SharedString>, table: impl Into<SharedString>) -> Self {
        Self {
            id: id.into(),
            table: table.into(),
            columns: Vec::new(),
            out: Vec::new(),
            into: Vec::new(),
            itself: Vec::new(),
            first: 0,
            chosen: None,
            on_open: None,
            on_more: None,
        }
    }

    /// The table's columns, in its order.
    pub fn columns(mut self, columns: impl IntoIterator<Item = MapColumn>) -> Self {
        self.columns.extend(columns);
        self
    }

    /// A table this one points to. The order given is the order of places:
    /// keep it, and a table keeps its place.
    pub fn points_to(mut self, relation: MapRelation) -> Self {
        self.out.push(relation);
        self
    }

    /// A table that points to this one.
    pub fn pointed_to_by(mut self, relation: MapRelation) -> Self {
        self.into.push(relation);
        self
    }

    /// A key that points to the table itself.
    pub fn points_to_itself(mut self, from: impl Into<SharedString>, to: impl Into<SharedString>) -> Self {
        self.itself.push(MapKey { from: from.into(), to: to.into() });
        self
    }

    /// The first column in sight when the map is first drawn (0-based).
    pub fn starts_at(mut self, column: usize) -> Self {
        self.first = column;
        self
    }

    /// The related table chosen when the map is first drawn.
    pub fn choosing(mut self, table: impl Into<SharedString>) -> Self {
        self.chosen = Some(table.into());
        self
    }

    /// A related table opened (a double click, or Enter on it): its name.
    pub fn on_open(mut self, handler: impl Fn(&SharedString, &mut Window, &mut App) + 'static) -> Self {
        self.on_open = Some(Rc::new(handler));
        self
    }

    /// "37 more tables" clicked, on the side given.
    pub fn on_more(mut self, handler: impl Fn(Side, &mut Window, &mut App) + 'static) -> Self {
        self.on_more = Some(Rc::new(handler));
        self
    }

    fn side(&self, side: Side) -> &[MapRelation] {
        match side {
            Side::Out => &self.out,
            Side::In => &self.into,
        }
    }

    /// Whether `column` holds a foreign key.
    fn points_out(&self, column: &str) -> bool {
        self.out.iter().flat_map(|r| r.keys.iter()).chain(self.itself.iter()).any(|k| column_names(&k.from).any(|c| c == column))
    }

    /// Whether a relation uses `column`, in either direction.
    fn is_key(&self, column: &str) -> bool {
        self.points_out(column) || self.into.iter().flat_map(|r| r.keys.iter()).chain(self.itself.iter()).any(|k| column_names(&k.to).any(|c| c == column))
    }

    /// Where `table` stands, when it has a place of its own.
    fn place_of(&self, table: &str) -> Option<(Side, usize)> {
        [Side::Out, Side::In].into_iter().find_map(|side| {
            let relations = self.side(side);
            relations.iter().take(placed(relations.len()).0).position(|r| *r.table == *table).map(|ix| (side, ix))
        })
    }

    /// The first column in sight that brings the key column of `chosen` to stand
    /// on the plane, or as near as the ends allow; `top` for a table that fits.
    fn bring_to_the_plane(&self, chosen: (Side, usize), top: usize) -> usize {
        let total = self.columns.len();
        let key = self.side(chosen.0).get(chosen.1).and_then(|r| r.keys.first());
        let name = key.and_then(|k| column_names(chosen.0.here(k)).next());
        let Some(at) = name.and_then(|name| self.columns.iter().position(|c| *c.name == *name)) else { return top };
        if total <= ALL_COLUMNS { top } else { at.saturating_sub(WINDOW / 2 - 1).min(total - WINDOW) }
    }

    /// A related table in words: "customers: customer_id points to its id".
    fn said(&self, side: Side, ix: usize) -> String {
        let relation = &self.side(side)[ix];
        let keys: Vec<String> = relation
            .keys
            .iter()
            .map(|MapKey { from, to }| match side {
                Side::Out => format!("{from} points to its {to}"),
                Side::In => format!("its {from} points to {to}"),
            })
            .collect();
        format!("{}: {}", relation.table, keys.join("; "))
    }

    /// The columns in sight, as a screen reader says them.
    fn columns_said(&self, top: usize) -> String {
        let (first, shown) = window_of(self.columns.len(), top);
        let said: Vec<String> = self.columns[first..first + shown]
            .iter()
            .map(|c| format!("{} {}{}", c.name, c.type_name, if c.primary { ", primary key" } else { "" }))
            .collect();
        said.join("; ")
    }
}

impl RenderOnce for SchemaMap {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let id = self.id.clone();
        let part = |what: &str| SharedString::from(format!("{id}-{what}"));
        let chosen = self.chosen.as_ref().and_then(|table| self.place_of(table));
        let first = self.first;
        let held = window.use_keyed_state(part("held"), cx, |_, cx| Held { top: first, rest: 0., chosen, pointed: None, over: false, focus: cx.focus_handle() });
        let total = self.columns.len();
        let (top, chosen, pointed, over, focus) = {
            let held = held.read(cx);
            (held.top, held.chosen, held.pointed, held.over, held.focus.clone())
        };
        let plan = Plan::new(&self, top, chosen);
        let (in_first, in_shown) = window_of(total, top);
        let mut marked = Marked {
            chosen,
            pointed,
            focused: None,
            hot: over || focus.is_focused(window),
            thumb: plan.scrolls.then(|| (in_first as f32 / total as f32, (in_first + in_shown) as f32 / total as f32)),
        };
        // The table is in the middle of the map.
        let (across, down) = plan.half;
        // Design pixels at the 15 px base, so the map grows with the text.
        let dp = |v: f32| rems(v / 15.);

        let mut reached: Vec<AnyElement> = Vec::new();
        for other in &plan.others {
            let (l, t, r, b) = other.block.frame();
            let (side, which) = (other.side, other.which);
            let prefix = if side == Side::Out { "out" } else { "in" };
            let (name, said) = match which {
                Some(ix) => (format!("{prefix}-{ix}"), self.said(side, ix)),
                None => {
                    let more = placed(self.side(side).len()).1;
                    let way = if side == Side::Out { "that it points to" } else { "that point to it" };
                    (format!("{prefix}-more"), format!("{more} more tables {way}: show the list"))
                }
            };
            let is_chosen = which.is_some_and(|ix| chosen == Some((side, ix)));
            let own_focus = window.use_keyed_state(part(&format!("{name}-focus")), cx, |_, cx| cx.focus_handle()).read(cx).clone();
            if own_focus.is_focused(window) {
                marked.focused = Some((side, which));
            }
            let (for_click, for_key) = (held.clone(), self.on_open.clone());
            let to_the_plane = which.map(|ix| self.bring_to_the_plane((side, ix), top));
            let table = which.map(|ix| self.side(side)[ix].table.clone());
            let (on_open, on_more, key_table) = (self.on_open.clone(), self.on_more.clone(), table.clone());
            reached.push(
                div()
                    .id(part(&name))
                    .test_support()
                    .role(Role::Button)
                    .aria_label(said)
                    .aria_selected(is_chosen)
                    .absolute()
                    // The side corners belong to no one: near ones would overlap.
                    .left(dp(l + 20. + across))
                    .top(dp(t + down))
                    .w(dp(r - l - 40.))
                    .h(dp(b - t))
                    // The block's own outline shows the focus.
                    .track_focus(&own_focus)
                    .tab_stop(true)
                    .on_click(move |event: &ClickEvent, window, cx| {
                        cx.stop_propagation();
                        match (which, &table) {
                            (Some(ix), Some(table)) => {
                                for_click.update(cx, |held, cx| {
                                    held.chosen = Some((side, ix));
                                    held.top = to_the_plane.unwrap_or(held.top);
                                    cx.notify();
                                });
                                if event.click_count() == 2
                                    && let Some(open) = &on_open
                                {
                                    open(table, window, cx);
                                }
                            }
                            _ => {
                                if let Some(more) = &on_more {
                                    more(side, window, cx);
                                }
                            }
                        }
                    })
                    .on_key_down(move |event, window, cx| {
                        if event.keystroke.key == "enter"
                            && let (Some(open), Some(table)) = (&for_key, &key_table)
                        {
                            cx.stop_propagation();
                            open(table, window, cx);
                        }
                    })
                    .into_any_element(),
            );
        }

        let (l, t, r, b) = plan.main.frame();
        let scrolls = plan.scrolls;
        let place = if scrolls { format!(", {} to {} in sight", in_first + 1, in_first + in_shown) } else { String::new() };
        let (for_wheel, for_move, for_hover, for_keys, for_focus) = (held.clone(), held.clone(), held.clone(), held.clone(), focus.clone());
        let stack = div()
            .id(part("columns"))
            .test_support()
            .role(Role::Group)
            .aria_label(format!("{}, {total} columns{place}", self.table))
            .aria_description(self.columns_said(top))
            .absolute()
            .left(dp(l + across))
            .top(dp(t + down))
            .w(dp(r - l))
            .h(dp(b - t))
            .when(scrolls, |d| {
                d.track_focus(&focus)
                    .tab_stop(true)
                    .on_mouse_move(move |_: &MouseMoveEvent, _, cx| {
                        for_move.update(cx, |held, cx| {
                            if !held.over {
                                held.over = true;
                                cx.notify();
                            }
                        });
                    })
                    .on_hover(move |on, _, cx| {
                        if !*on {
                            for_hover.update(cx, |held, cx| {
                                held.over = false;
                                held.rest = 0.;
                                cx.notify();
                            });
                        }
                    })
                    .on_scroll(move |event, window, cx| {
                        if !for_wheel.read(cx).over {
                            return;
                        }
                        cx.stop_propagation();
                        let by = event.delta.pixel_delta(window.line_height()).y / rems(LAYER / 15.).to_pixels(window.rem_size());
                        for_wheel.update(cx, |held, cx| held.turn(by, total, cx));
                    })
                    .on_click(move |_, window, cx| {
                        cx.stop_propagation();
                        for_focus.focus(window, cx);
                    })
                    .on_key_down(move |event, _, cx| {
                        let page = WINDOW as isize - 2;
                        let by = match event.keystroke.key.as_str() {
                            "up" => -1,
                            "down" => 1,
                            "pageup" => -page,
                            "pagedown" => page,
                            "home" => -(total as isize),
                            "end" => total as isize,
                            _ => return,
                        };
                        cx.stop_propagation();
                        for_keys.update(cx, |held, cx| held.scroll(by, total, cx));
                    })
            });

        // What is chosen, in words; the line keeps its place while empty.
        let said = chosen.map(|(side, ix)| {
            let relation = &self.side(side)[ix];
            let keys: Vec<String> = relation
                .keys
                .iter()
                .map(|MapKey { from, to }| match side {
                    Side::Out => format!("{}.{from} → {}.{to}", self.table, relation.table),
                    Side::In => format!("{}.{from} → {}.{to}", relation.table, self.table),
                })
                .collect();
            words(keys.join("   ")).id(part("said")).truncate()
        });
        // The column under the pointer in full: the drawing may cut it.
        let pointed_said = pointed.and_then(|pointed| plan.said(pointed)).map(|said| words(said).id(part("pointed")).truncate());
        let (clear, for_pointer) = (held.clone(), held.clone());
        let drawing = canvas(
            |bounds, window, _| window.insert_hitbox(bounds, HitboxBehavior::Normal),
            move |bounds, hitbox, window, cx| {
                let scale = f32::from(window.rem_size()) / 15.;
                paint::paint(&plan, marked, scale, bounds, window, cx);
                let middle = bounds.center();
                window.on_mouse_event(move |event: &MouseMoveEvent, phase, window, cx| {
                    if !phase.bubble() {
                        return;
                    }
                    let point = (f32::from(event.position.x - middle.x) / scale, f32::from(event.position.y - middle.y) / scale);
                    let now = if hitbox.is_hovered(window) { plan.at(point) } else { None };
                    if for_pointer.read(cx).pointed != now {
                        for_pointer.update(cx, |held, cx| {
                            held.pointed = now;
                            cx.notify();
                        });
                    }
                });
            },
        )
        .absolute()
        .size_full();
        let muted = cx.theme().muted_foreground;
        v_flex()
            .id(id.clone())
            .test_support()
            .flex_none()
            .w(dp(2. * across))
            .child(
                div()
                    .id(part("grid"))
                    .test_support()
                    .relative()
                    .w_full()
                    .h(dp(2. * down))
                    // A click beside everything lets the choice go.
                    .on_click(move |_, _, cx| {
                        clear.update(cx, |held, cx| {
                            held.chosen = None;
                            cx.notify();
                        });
                    })
                    .child(drawing)
                    .child(stack)
                    .children(reached),
            )
            .child(
                h_flex()
                    .w_full()
                    .h(rems(1.6))
                    .px_3()
                    .gap_3()
                    .text_xs()
                    .text_color(muted)
                    .child(div().flex_1().min_w_0().children(said))
                    .child(div().min_w_0().children(pointed_said)),
            )
    }
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;

    use gpui_kit::test::TestWindowExt as _;
    use gpui_kit::{ScrollDelta, TestAppContext, point, px};

    use super::*;
    use crate::system::harness;

    fn orders(id: &'static str) -> SchemaMap {
        SchemaMap::new(id, "orders")
            .columns([MapColumn::new("id", "bigint").primary(), MapColumn::new("customer_id", "bigint"), MapColumn::new("status", "text")])
            .points_to(MapRelation::new("customers").columns([MapColumn::new("id", "bigint").primary(), MapColumn::new("name", "text")]).key("customer_id", "id"))
            .pointed_to_by(MapRelation::new("refunds").key("order_id", "id"))
    }

    /// 200 columns, two of them keys: the second and the hundredth.
    fn tall(id: &'static str) -> SchemaMap {
        let columns = (0..200).map(|n| match n {
            1 => MapColumn::new("centre_id", "bigint"),
            99 => MapColumn::new("reviewer_id", "bigint"),
            n => MapColumn::new(format!("c{n}"), "numeric"),
        });
        SchemaMap::new(id, "budget")
            .columns(columns)
            .points_to(MapRelation::new("centres").key("centre_id", "id"))
            .points_to(MapRelation::new("staff").key("reviewer_id", "id"))
    }

    fn stack_said(window: &Window) -> String {
        window.find("map-columns").label().unwrap_or_default().to_string()
    }

    /// Tables it points to stand on the right and those that point to it on
    /// the left, each named with its keys; a click chooses one and says its
    /// key, a double click opens it, a click beside lets go.
    #[gpui_kit::test]
    fn related_tables_stand_by_their_direction_and_are_chosen_by_a_click(cx: &mut TestAppContext) {
        let opened = Rc::new(RefCell::new(Vec::new()));
        let seen = opened.clone();
        let window = harness::mount_sized(cx, 900., 600., move |_, _| {
            let seen = seen.clone();
            orders("map").on_open(move |table, _, _| seen.borrow_mut().push(table.to_string())).into_any_element()
        });
        harness::look(cx, window, |window, _| {
            let (stack, out, into) = (window.find("map-columns"), window.find("map-out-0"), window.find("map-in-0"));
            assert_eq!(stack.label(), Some("orders, 3 columns"));
            assert_eq!(out.label(), Some("customers: customer_id points to its id"));
            assert_eq!(into.label(), Some("refunds: its order_id points to id"));
            assert!(out.bounds().left() >= stack.bounds().right() && into.bounds().right() <= stack.bounds().left());
            assert!(harness::labels(window).is_empty(), "nothing is chosen");
        });
        harness::act(cx, window, |window, cx| window.click("map-in-0", cx));
        harness::look(cx, window, |window, _| assert_eq!(harness::labels(window), ["refunds.order_id → orders.id"]));
        assert!(opened.borrow().is_empty(), "one click only chooses");
        harness::act(cx, window, |window, cx| window.double_click("map-out-0", cx));
        assert_eq!(*opened.borrow(), ["customers"]);
        harness::look(cx, window, |window, _| assert_eq!(harness::labels(window), ["orders.customer_id → customers.id"]));
    }

    /// The pointer on a column says it in full under the map; on a top face or
    /// on "3 more above" there is no column to say.
    #[gpui_kit::test]
    fn the_column_under_the_pointer_is_said_in_full(cx: &mut TestAppContext) {
        let window = harness::mount_sized(cx, 900., 700., |_, _| tall("map").starts_at(3).into_any_element());
        // The middle of the block's box: the fifth layer, under the words over
        // the columns.
        harness::act(cx, window, |window, cx| window.hover("map-columns", cx));
        harness::look(cx, window, |window, _| assert_eq!(harness::labels(window), ["budget.c6 numeric"]));
        harness::act(cx, window, |window, cx| window.scroll("map-columns", ScrollDelta::Pixels(point(px(0.), px(-25.))), cx));
        harness::look(cx, window, |window, _| assert_eq!(harness::labels(window), ["budget.c7 numeric"], "the row stays under the pointer, the columns move"));
        // A related table's middle is on its top face.
        harness::act(cx, window, |window, cx| window.hover("map-out-0", cx));
        harness::look(cx, window, |window, _| assert!(harness::labels(window).is_empty()));
    }

    /// A tall table shows twelve columns at a time: the wheel over it scrolls
    /// them and stops at the ends, nothing else moves, and choosing a table
    /// brings its key column to stand on the plane, or as near as the ends
    /// allow.
    #[gpui_kit::test]
    fn a_tall_tables_columns_scroll_in_place(cx: &mut TestAppContext) {
        let window = harness::mount_sized(cx, 900., 700., |_, _| tall("map").starts_at(94).into_any_element());
        let before = harness::look(cx, window, |window, _| {
            assert_eq!(stack_said(window), "budget, 200 columns, 95 to 106 in sight");
            (window.find("map-columns").bounds(), window.find("map-out-0").bounds())
        });
        harness::act(cx, window, |window, cx| window.scroll("map-columns", ScrollDelta::Pixels(point(px(0.), px(-70.))), cx));
        harness::look(cx, window, |window, _| {
            assert_eq!(stack_said(window), "budget, 200 columns, 98 to 109 in sight");
            assert_eq!((window.find("map-columns").bounds(), window.find("map-out-0").bounds()), before, "only the columns moved");
        });
        harness::act(cx, window, |window, cx| window.scroll("map-columns", ScrollDelta::Pixels(point(px(0.), px(-90_000.))), cx));
        harness::look(cx, window, |window, _| assert_eq!(stack_said(window), "budget, 200 columns, 189 to 200 in sight"));
        harness::act(cx, window, |window, cx| window.click("map-out-0", cx));
        harness::look(cx, window, |window, _| assert_eq!(stack_said(window), "budget, 200 columns, 1 to 12 in sight", "centre_id is the second column"));
        harness::act(cx, window, |window, cx| window.click("map-out-1", cx));
        harness::look(cx, window, |window, _| assert_eq!(stack_said(window), "budget, 200 columns, 95 to 106 in sight", "reviewer_id, the hundredth, is the last over the plane"));
    }

    /// Five tables to a side have places; of more, four keep theirs and the
    /// last place says how many are left and asks for the list.
    #[gpui_kit::test]
    fn past_five_tables_the_last_place_stands_for_the_rest(cx: &mut TestAppContext) {
        let asked = Rc::new(RefCell::new(Vec::new()));
        let seen = asked.clone();
        let window = harness::mount_sized(cx, 1300., 700., move |_, _| {
            let seen = seen.clone();
            let map = (0..41).fold(orders("map"), |map, n| map.pointed_to_by(MapRelation::new(format!("t{n}")).key("order_id", "id")));
            map.on_more(move |side, _, _| seen.borrow_mut().push(side)).into_any_element()
        });
        harness::look(cx, window, |window, _| {
            assert_eq!(window.find("map-in-0").label(), Some("refunds: its order_id points to id"), "the first keeps its place");
            assert!(window.try_find("map-in-3").is_some() && window.try_find("map-in-4").is_none());
            assert_eq!(window.find("map-in-more").label(), Some("38 more tables that point to it: show the list"));
        });
        harness::act(cx, window, |window, cx| window.click("map-in-more", cx));
        assert_eq!(*asked.borrow(), [Side::In]);
    }
}
