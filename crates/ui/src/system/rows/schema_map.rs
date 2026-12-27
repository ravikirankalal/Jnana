//! SchemaMap: one table as an isometric block in the middle of a grid, and the
//! tables it is related to around it (board `schema-map`, phase 34, an
//! experiment). Its name and a summary are on the top face, a layer for each
//! column goes round the two side faces, the name on the left one and the type
//! on the right one. Related tables are blocks of the same make with a few of
//! their columns. The grid's plane cuts every block through its middle, and
//! the lines between tables lie in that plane. Tables it points to stand on
//! the right, tables that point to it on the left, so every line runs from left
//! to right; a line has the colour of the key this table has in it.
//!
//! It fills the space it is given: the plane has no end, and the user moves
//! about in it and zooms (`place` has the rules).
//!
//! What it does by itself: the pointer on a column lights its row and says it
//! in full in the corner; a click or Space chooses a related table, whose
//! line and key columns then stand out (a double click or Enter opens it, by
//! the owner's `on_open`); the columns of a tall table move through the plane
//! by wheel or keys, and choosing a relation brings its key column to it. Both
//! start from what the builders say and are kept while the map is drawn.
//!
//! One canvas draws it; only what can be reached (the columns, each related
//! table) is an element over it, named for a screen reader. They are placed
//! when the canvas knows its size, so nothing waits for a second frame.
//!
//! - `plan`: where everything stands.
//! - `sight`: what of it is in sight.
//! - `place`: what the user's hand makes of that, and what is kept.
//! - `paint`: how it is drawn.
//! - `lettering`: words that follow a sloping face.
//!
//! Not here: the same content as a list (`ListRow` under `SectionHeader`), the
//! tab around it, reading keys, and opening another table (the owner's).

mod lettering;
mod paint;
mod place;
mod plan;
mod sight;

use std::collections::HashSet;
use std::rc::Rc;

use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::{ActiveTheme as _, Sizable as _, h_flex};
use gpui_kit::{
    AnyElement, App, AvailableSpace, Bounds, ClickEvent, CursorStyle, Entity, Hitbox, HitboxBehavior, InteractiveElement as _, IntoElement, MouseButton,
    MouseDownEvent, MouseMoveEvent, MouseUpEvent, ParentElement as _, Pixels, RenderOnce, Role, SharedString, StatefulInteractiveElement as _, Styled as _, Window,
    canvas, div, prelude::FluentBuilder as _, px, rems, size,
};

use crate::AppIcon;
use crate::system::{IconButton, words};
use paint::Marked;
pub use place::MapPlace;
use place::{Shown, can_step};
use plan::{ALL_COLUMNS, LAYER, Plan, Pointed, WINDOW, placed, window_of};
use sight::{Frame, Pane, WORDS};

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
    id: SharedString,
    table: SharedString,
    columns: Vec<MapColumn>,
    keys: Vec<MapKey>,
}

impl MapRelation {
    /// The table in words, with its schema where that is another: one of
    /// these for each related table and side, however many keys there are.
    pub fn new(table: impl Into<SharedString>) -> Self {
        let table = table.into();
        Self { id: table.clone(), table, columns: Vec::new(), keys: Vec::new() }
    }

    /// What `choosing` and `on_open` know it by, instead of its words: those
    /// can be the same for two tables ("audit.logins" is also a name). It must
    /// stay the same when the table is read again.
    pub fn id(mut self, id: impl Into<SharedString>) -> Self {
        self.id = id.into();
        self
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

/// How far reading something for the map has come. The map never says that
/// there is nothing unless it is `Done`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum MapRead {
    #[default]
    Done,
    Reading,
    Failed,
}

type OnOpen = Rc<dyn Fn(&SharedString, &mut Window, &mut App)>;
type OnMore = Rc<dyn Fn(Side, &mut Window, &mut App)>;

/// What a map shows: a table, its columns and its relations. It never changes
/// once made: an owner keeps it in an `Rc`, gives the same one to every draw
/// and makes another when it learns something. The map lays out each one once,
/// however large it is and however often it is drawn.
pub struct MapTable {
    table: SharedString,
    columns: Vec<MapColumn>,
    out: Vec<MapRelation>,
    into: Vec<MapRelation>,
    /// Keys that point to the table itself.
    itself: Vec<MapKey>,
    columns_read: MapRead,
    relations_read: MapRead,
}

impl MapTable {
    pub fn new(table: impl Into<SharedString>) -> Self {
        Self {
            table: table.into(),
            columns: Vec::new(),
            out: Vec::new(),
            into: Vec::new(),
            itself: Vec::new(),
            columns_read: MapRead::Done,
            relations_read: MapRead::Done,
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

    /// How far reading the columns has come; without any, the map says it.
    pub fn columns_read(mut self, state: MapRead) -> Self {
        self.columns_read = state;
        self
    }

    /// How far reading the keys has come, both ways: until it is done, the map
    /// says that instead of a number of relations.
    pub fn relations_read(mut self, state: MapRead) -> Self {
        self.relations_read = state;
        self
    }

    fn side(&self, side: Side) -> &[MapRelation] {
        match side {
            Side::Out => &self.out,
            Side::In => &self.into,
        }
    }

    /// Of so many tables it points to and that point to it, how many of each
    /// are drawn, the first ones; the rest are only counted, so their columns
    /// needn't be given.
    pub fn drawn_of(points_to: usize, pointed_to_by: usize) -> (usize, usize) {
        (placed(points_to, pointed_to_by).0, placed(pointed_to_by, points_to).0)
    }

    /// How many tables of a side have a place, and how many share the last.
    fn placed(&self, side: Side) -> (usize, usize) {
        match side {
            Side::Out => placed(self.out.len(), self.into.len()),
            Side::In => placed(self.into.len(), self.out.len()),
        }
    }

    /// Whether `column` holds a foreign key.
    fn points_out(&self, column: &str) -> bool {
        self.out.iter().flat_map(|r| r.keys.iter()).chain(self.itself.iter()).any(|k| column_names(&k.from).any(|c| c == column))
    }

    /// The columns a relation uses, in either direction. Gathered once for a
    /// drawing: a table may have a thousand columns and a hundred relations.
    fn key_columns(&self) -> HashSet<&str> {
        let out = self.out.iter().flat_map(|r| r.keys.iter()).chain(self.itself.iter()).map(|k| &k.from);
        let into = self.into.iter().flat_map(|r| r.keys.iter()).chain(self.itself.iter()).map(|k| &k.to);
        out.chain(into).flat_map(|names| column_names(names)).collect()
    }

    /// Where the table `id` stands, when it has a place of its own; on `side`
    /// alone if that is known.
    fn place_of(&self, side: Option<Side>, id: &str) -> Option<(Side, usize)> {
        [Side::Out, Side::In].into_iter().filter(|s| side.is_none_or(|side| side == *s)).find_map(|side| {
            self.side(side).iter().take(self.placed(side).0).position(|r| *r.id == *id).map(|ix| (side, ix))
        })
    }

    /// The first column in sight that makes column `at` stand on the plane, or
    /// as near as the ends allow.
    fn standing(&self, at: usize) -> usize {
        at.saturating_sub(WINDOW / 2 - 1).min(self.columns.len().saturating_sub(WINDOW))
    }

    /// Why there is no number of relations to say.
    fn relations_unread(&self) -> Option<&'static str> {
        match self.relations_read {
            MapRead::Done => None,
            MapRead::Reading => Some("reading keys…"),
            MapRead::Failed => Some("keys not read"),
        }
    }

    /// "8 columns", or how far reading them has come.
    fn columns_counted(&self) -> String {
        match (self.columns.len(), self.columns_read) {
            (0, MapRead::Reading) => "reading columns…".into(),
            (0, MapRead::Failed) => "columns not read".into(),
            (1, _) => "1 column".into(),
            (n, _) => format!("{n} columns"),
        }
    }

    /// The first column in sight that brings the key column of `chosen` to stand
    /// on the plane, or as near as the ends allow; `top` for a table that fits.
    fn bring_to_the_plane(&self, chosen: (Side, usize), top: usize) -> usize {
        let key = self.side(chosen.0).get(chosen.1).and_then(|r| r.keys.first());
        let name = key.and_then(|k| column_names(chosen.0.here(k)).next());
        let Some(at) = name.and_then(|name| self.columns.iter().position(|c| *c.name == *name)) else { return top };
        if self.columns.len() <= ALL_COLUMNS { top } else { self.standing(at) }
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

    /// The columns in sight, and the keys that point to the table itself, which
    /// no other element names, as a screen reader says them.
    fn columns_said(&self, top: usize) -> String {
        let (first, shown) = window_of(self.columns.len(), top);
        let said: Vec<String> = self.columns[first..first + shown]
            .iter()
            .map(|c| format!("{} {}{}", c.name, c.type_name, if c.primary { ", primary key" } else { "" }))
            .chain(self.itself.iter().map(|k| format!("{} points to {} of {} itself", k.from, k.to, self.table)))
            .collect();
        said.join("; ")
    }

    /// The table with the columns in sight, as a screen reader names it.
    fn stack_said(&self, top: usize) -> String {
        let (first, shown) = window_of(self.columns.len(), top);
        let place = if self.columns.len() > ALL_COLUMNS { format!(", {} to {} in sight", first + 1, first + shown) } else { String::new() };
        let unread = self.relations_unread().map(|words| format!(", {words}")).unwrap_or_default();
        format!("{}, {}{place}{unread}", self.table, self.columns_counted())
    }
}

#[derive(IntoElement)]
pub struct SchemaMap {
    id: SharedString,
    table: Rc<MapTable>,
    first: usize,
    chosen: Option<SharedString>,
    finding: Option<SharedString>,
    place: Option<Entity<MapPlace>>,
    on_open: Option<OnOpen>,
    on_more: Option<OnMore>,
}

impl SchemaMap {
    /// `id` is unique per map: the stack is `{id}-columns`, a related table
    /// `{id}-out-{n}` or `{id}-in-{n}`, the rest of a side `{id}-out-more` or
    /// `{id}-in-more`; in the corner, `{id}-said` is the relation chosen and
    /// `{id}-pointed` the column under the pointer. The same `Rc` as at the
    /// last draw is not laid out again.
    pub fn new(id: impl Into<SharedString>, table: impl Into<Rc<MapTable>>) -> Self {
        Self { id: id.into(), table: table.into(), first: 0, chosen: None, finding: None, place: None, on_open: None, on_more: None }
    }

    /// The first column in sight when the map is first drawn (0-based).
    pub fn starts_at(mut self, column: usize) -> Self {
        self.first = column;
        self
    }

    /// The related table chosen when the map is first drawn, by its id.
    pub fn choosing(mut self, table: impl Into<SharedString>) -> Self {
        self.chosen = Some(table.into());
        self
    }

    /// The column looked for: when it is another than at the last draw it is
    /// scrolled into sight, and its row is lit while the pointer is on none.
    pub fn finding(mut self, column: impl Into<SharedString>) -> Self {
        self.finding = Some(column.into());
        self
    }

    /// Keeps the user's place in the owner's hands, so it is still there when
    /// the map comes back into sight. The owner observes it and draws again
    /// when it changes.
    pub fn kept_in(mut self, place: &Entity<MapPlace>) -> Self {
        self.place = Some(place.clone());
        self
    }

    /// A related table opened (a double click, or Enter on it): its id.
    pub fn on_open(mut self, handler: impl Fn(&SharedString, &mut Window, &mut App) + 'static) -> Self {
        self.on_open = Some(Rc::new(handler));
        self
    }

    /// "37 more tables" clicked, on the side given.
    pub fn on_more(mut self, handler: impl Fn(Side, &mut Window, &mut App) + 'static) -> Self {
        self.on_more = Some(Rc::new(handler));
        self
    }
}

/// A map laid out for the space it has, ready to be painted.
struct Laid {
    plan: Rc<Plan>,
    marked: Marked,
    shown: Shown,
    hitbox: Hitbox,
    /// What can be reached, the words in the corner and the buttons.
    over: AnyElement,
}

impl RenderOnce for SchemaMap {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let id = self.id.clone();
        let part = |what: &str| SharedString::from(format!("{id}-{what}"));
        let held = match &self.place {
            Some(place) => place.clone(),
            None => window.use_keyed_state(part("held"), cx, |_, cx| MapPlace::new(cx)),
        };
        if !held.read(cx).drawn {
            let (first, chosen) = (self.first, self.chosen.clone().map(|id| (None, id)));
            held.update(cx, |held, _| {
                held.drawn = true;
                held.top = first;
                held.chosen = chosen;
            });
        }
        let total = self.table.columns.len();
        let scrolls = total > ALL_COLUMNS;
        let plane_focus = held.read(cx).plane_focus.clone();
        let (for_click, for_wheel, for_pinch, for_keys, for_paint) = (held.clone(), held.clone(), held.clone(), held.clone(), held.clone());
        let drawing = canvas(move |bounds, window, cx| self.lay(&held, bounds, window, cx), move |_, laid, window, cx| laid.paint(&for_paint, window, cx))
            .absolute()
            .size_full();
        div().id(id.clone()).test_support().size_full().child(
            div()
                .id(part("grid"))
                .test_support()
                .relative()
                .size_full()
                .overflow_hidden()
                .bg(cx.theme().background)
                .track_focus(&plane_focus)
                // A click beside everything lets the choice go.
                .on_click(move |event, _, cx| {
                    for_click.update(cx, |held, cx| {
                        if !held.was_dragged() || event.is_keyboard() {
                            held.chosen = None;
                            cx.notify();
                        }
                    });
                })
                .on_scroll(move |event, window, cx| {
                    cx.stop_propagation();
                    let line = window.line_height();
                    for_wheel.update(cx, |held, cx| held.wheel(event, line, scrolls, total, cx));
                })
                .on_pinch(move |event, _, cx| {
                    cx.stop_propagation();
                    for_pinch.update(cx, |held, cx| held.zoom((1. + event.delta).max(0.1), event.position, cx));
                })
                .on_key_down(move |event, _, cx| {
                    if for_keys.update(cx, |held, cx| held.key(&event.keystroke, cx)) {
                        cx.stop_propagation();
                    }
                })
                .child(drawing),
        )
    }
}

impl Laid {
    fn paint(self, held: &Entity<MapPlace>, window: &mut Window, cx: &mut App) {
        let Self { plan, marked, shown, hitbox, mut over } = self;
        paint::paint(&plan, marked, &shown, window, cx);
        if held.read(cx).is_dragging() {
            window.set_cursor_style(CursorStyle::ClosedHand, &hitbox);
        }
        over.paint(window, cx);

        let (origin, scale) = (shown.origin(window.scale_factor()), shown.scale());
        // Heard before what lies over the map: a click there asks whether the
        // press that ends it was a drag.
        let (for_press, for_release, held, pressed_on) = (held.clone(), held.clone(), held.clone(), hitbox.clone());
        window.on_mouse_event(move |event: &MouseDownEvent, phase, window, cx| {
            if phase.bubble() && event.button == MouseButton::Left && pressed_on.is_hovered(window) {
                for_press.update(cx, |held, _| held.press(event.position));
            }
        });
        // Anywhere: a drag may end outside.
        window.on_mouse_event(move |_: &MouseUpEvent, phase, _, cx| {
            if phase.bubble() {
                for_release.update(cx, |held, cx| held.release(cx));
            }
        });
        window.on_mouse_event(move |event: &MouseMoveEvent, phase, window, cx| {
            if !phase.bubble() {
                return;
            }
            let point = (f32::from(event.position.x - origin.x) / scale, f32::from(event.position.y - origin.y) / scale);
            let pointed = if hitbox.is_hovered(window) { plan.at(point) } else { None };
            let pressed = event.pressed_button == Some(MouseButton::Left);
            held.update(cx, |held, cx| held.point_at(event.position, pressed, pointed, cx));
        });
    }
}

impl SchemaMap {
    /// Lays the map out in `bounds`: what is in sight, and an element over
    /// everything that can be reached.
    fn lay(self, held: &Entity<MapPlace>, bounds: Bounds<Pixels>, window: &mut Window, cx: &mut App) -> Laid {
        // Under what is laid over it.
        let hitbox = window.insert_hitbox(bounds, HitboxBehavior::Normal);
        let id = self.id.clone();
        let part = |what: &str| SharedString::from(format!("{id}-{what}"));
        let table = self.table.clone();
        let total = table.columns.len();
        let found_at = held.update(cx, |held, _| held.look_for(&table, self.finding.as_ref()));
        // Once for each column looked for, and only when it is there: after
        // that the user scrolls. No notify: this draw shows it.
        let newly_found = held.read(cx).found != self.finding && (found_at.is_some() || self.finding.is_none());
        if newly_found {
            let (found, top) = (self.finding.clone(), found_at.map(|at| table.standing(at)));
            held.update(cx, |held, _| {
                held.found = found;
                held.top = top.unwrap_or(held.top);
            });
        }
        let (top, chosen, pointed, focus) = {
            let held = held.read(cx);
            let chosen = held.chosen.as_ref().and_then(|(side, id)| table.place_of(*side, id));
            (held.top, chosen, held.pointed, held.columns_focus.clone())
        };
        let (in_first, in_shown) = window_of(total, top);
        let plan = held.update(cx, |held, _| held.plan(&table, in_first, chosen));
        // What the pointer was on may have gone since it last moved.
        let pointed = pointed.and_then(|pointed| plan.still(pointed));
        let found = found_at.filter(|at| (in_first..in_first + in_shown).contains(at));
        let found = found.map(|at| Pointed { block: None, column: Some(at - in_first + usize::from(plan.scrolls)) });
        let pointed = pointed.filter(|p| p.column.is_some()).or(found).or(pointed);
        let mut marked = Marked {
            chosen,
            pointed,
            focused: None,
            hot: pointed.is_some_and(|p| p.block.is_none()) || focus.is_focused(window),
            thumb: plan.scrolls.then(|| (in_first as f32 / total as f32, (in_first + in_shown) as f32 / total as f32)),
        };

        // A related table's focus stays with the table when it moves to
        // another place: Enter must never open one that wasn't focused.
        let prefix = |side: Side| if side == Side::Out { "out" } else { "in" };
        let focuses: Vec<_> = plan
            .others
            .iter()
            .map(|other| {
                let key = part(&match other.which {
                    Some(ix) => format!("{}-focus-of-{}", prefix(other.side), table.side(other.side)[ix].id),
                    None => format!("{}-focus-more", prefix(other.side)),
                });
                // A tab stop on the handle itself: an element that tracks a
                // handle passes its own `tab_stop` by.
                let focus = window.use_keyed_state(key.clone(), cx, |_, cx| cx.focus_handle().tab_stop(true)).read(cx).clone();
                (key, focus)
            })
            .collect();

        // What the keyboard came to, and what was found, come into sight.
        let on_other = focuses.iter().position(|(_, focus)| focus.is_focused(window));
        let on_columns = focus.is_focused(window).then(|| part("focus-of-columns"));
        let has_focus = on_other.map(|ix| focuses[ix].0.clone()).or(on_columns);
        let came = has_focus.is_some() && held.read(cx).had_focus != has_focus && window.last_input_was_keyboard();
        let row: Option<Frame> = found.filter(|_| newly_found).and_then(|found| found.column).map(|ix| {
            let ((wide, down), top) = (plan.main.face(), plan.main.top_of(ix));
            (-wide, -top, wide, down - top + LAYER)
        });
        let reveal = row.or_else(|| came.then(|| on_other.map_or(&plan.main, |ix| &plan.others[ix].block).frame()));
        // Design pixels at the 15 px base, so the map grows with the text.
        let pane = Pane { wide: bounds.size.width.into(), tall: bounds.size.height.into(), base: f32::from(window.rem_size()) / 15. };
        let shown = held.update(cx, |held, _| {
            held.had_focus = has_focus;
            held.draw(bounds, pane, plan.half, reveal)
        });
        let (origin, scale) = (shown.origin(window.scale_factor()) - bounds.origin, shown.scale());
        // A box of the plan, in the pane.
        let boxed = move |(l, t, r, b): Frame| {
            div().absolute().left(origin.x + px(l * scale)).top(origin.y + px(t * scale)).w(px((r - l) * scale)).h(px((b - t) * scale))
        };

        let mut reached: Vec<AnyElement> = Vec::new();
        for (other, (_, own_focus)) in plan.others.iter().zip(&focuses) {
            let (l, t, r, b) = other.block.frame();
            let (side, which) = (other.side, other.which);
            let prefix = prefix(side);
            let name = which.map_or_else(|| format!("{prefix}-more"), |ix| format!("{prefix}-{ix}"));
            let is_chosen = which.is_some_and(|ix| chosen == Some((side, ix)));
            let whole = table.clone();
            let table = which.map(|ix| (ix, table.side(side)[ix].id.clone()));
            if own_focus.is_focused(window) {
                marked.focused = Some((side, which));
            }
            let (for_click, for_key) = (held.clone(), self.on_open.clone());
            let (on_open, on_more, key_table) = (self.on_open.clone(), self.on_more.clone(), table.clone());
            reached.push(
                // The side corners belong to no one: near ones would overlap.
                boxed((l + 20., t, r - 20., b))
                    .id(part(&name))
                    .test_support()
                    .role(Role::Button)
                    .aria_label(other.said.clone())
                    .aria_selected(is_chosen)
                    // The block's own outline shows the focus.
                    .track_focus(own_focus)
                    .on_click(move |event: &ClickEvent, window, cx| {
                        cx.stop_propagation();
                        if for_click.read(cx).was_dragged() && !event.is_keyboard() {
                            return;
                        }
                        match &table {
                            Some((ix, table)) => {
                                for_click.update(cx, |held, cx| {
                                    held.chosen = Some((Some(side), table.clone()));
                                    held.top = whole.bring_to_the_plane((side, *ix), held.top);
                                    cx.notify();
                                });
                                if event.click_count() == 2
                                    && let Some(open) = &on_open
                                {
                                    open(table, window, cx);
                                }
                            }
                            None => {
                                if let Some(more) = &on_more {
                                    more(side, window, cx);
                                }
                            }
                        }
                    })
                    .on_key_down(move |event, window, cx| {
                        if event.keystroke.key == "enter"
                            && let (Some(open), Some((_, table))) = (&for_key, &key_table)
                        {
                            cx.stop_propagation();
                            open(table, window, cx);
                        }
                    })
                    .into_any_element(),
            );
        }

        let scrolls = plan.scrolls;
        let (for_drag, for_keys, for_focus) = (held.clone(), held.clone(), focus.clone());
        let stack = boxed(plan.main.frame())
            .id(part("columns"))
            .test_support()
            .role(Role::Group)
            .aria_label(plan.said_of_main.clone())
            .aria_description(plan.said_of_columns.clone())
            .when(scrolls, |d| {
                d.track_focus(&focus)
                    .on_click(move |_, window, cx| {
                        cx.stop_propagation();
                        if !for_drag.read(cx).was_dragged() {
                            for_focus.focus(window, cx);
                        }
                    })
                    .on_key_down(move |event, _, cx| {
                        let with = event.keystroke.modifiers;
                        if with.control || with.alt || with.shift || with.platform {
                            return;
                        }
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

        // What is chosen, in words.
        let said = chosen.map(|(side, ix)| {
            let relation = &table.side(side)[ix];
            let keys: Vec<String> = relation
                .keys
                .iter()
                .map(|MapKey { from, to }| match side {
                    Side::Out => format!("{}.{from} → {}.{to}", table.table, relation.table),
                    Side::In => format!("{}.{from} → {}.{to}", relation.table, table.table),
                })
                .collect();
            words(keys.join("   ")).id(part("said")).truncate()
        });
        // The column under the pointer in full: the drawing may cut it. From
        // far off, the table.
        if shown.sight.zoom < WORDS {
            marked.pointed = pointed.map(|pointed| Pointed { column: None, ..pointed });
        }
        let pointed_said = marked.pointed.and_then(|pointed| plan.said(pointed, shown.sight.zoom < WORDS));
        let pointed_said = pointed_said.map(|said| words(said).id(part("pointed")).truncate());

        let theme = cx.theme();
        let (ground, radius, muted) = (theme.background, theme.radius, theme.muted_foreground);
        let said_in = |words: AnyElement| div().min_w_0().px_2().rounded(radius).bg(ground).child(words);
        // Beside the buttons, which keep their place.
        let corner = h_flex()
            .absolute()
            .left_2()
            .bottom_2()
            .max_w((bounds.size.width - rems(12.).to_pixels(window.rem_size())).max(px(0.)))
            .gap_2()
            .text_xs()
            .text_color(muted)
            .children(said.map(|said| said_in(said.into_any_element())))
            .children(pointed_said.map(|said| said_in(said.into_any_element())));
        let lost = !plan.blocks().iter().any(|(_, block)| shown.sight.sees(block.frame(), pane));
        let way_back = held.clone();
        let over = div()
            .relative()
            .w(bounds.size.width)
            .h(bounds.size.height)
            .child(stack)
            .children(reached)
            .child(corner)
            .child(zoom_buttons(&id, held, &shown, cx))
            .when(lost, |over| {
                let back = IconButton::labelled(part("back"), AppIcon::Maximize, "Back to the table")
                    .outline()
                    .on_click(move |_, _, cx| way_back.update(cx, |held, cx| held.go_back(true, cx)));
                over.child(h_flex().absolute().top_4().left_0().w_full().justify_center().child(div().occlude().rounded(radius).bg(ground).child(back)))
            });
        let mut over = over.into_any_element();
        let space = size(AvailableSpace::Definite(bounds.size.width), AvailableSpace::Definite(bounds.size.height));
        over.prepaint_as_root(bounds.origin, space, window, cx);
        Laid { plan, marked, shown, hitbox, over }
    }
}

/// Out, the zoom, in, and everything into sight: always in the corner, so
/// there is a way back from anywhere.
fn zoom_buttons(id: &SharedString, held: &Entity<MapPlace>, shown: &Shown, cx: &App) -> AnyElement {
    let theme = cx.theme();
    let part = |what: &str| SharedString::from(format!("{id}-{what}"));
    let keys = |key: &str| if cfg!(target_os = "macos") { format!("⌘{key}") } else { format!("Ctrl+{key}") };
    let zoom = shown.sight.zoom;
    let level = format!("{}%", (zoom * 100.).round());
    let step = |nearer: bool, icon: AppIcon, what: &str, words: &'static str, key: &str| {
        let held = held.clone();
        let button = IconButton::in_bar_end(part(what), icon, words)
            .tooltip(format!("{words} ({})", keys(key)))
            .on_click(move |_, _, cx| held.update(cx, |held, cx| held.step(nearer, cx)));
        if can_step(zoom, nearer) { button } else { button.disabled_because("no further") }
    };
    let (to_full, to_all) = (held.clone(), held.clone());
    h_flex()
        .absolute()
        .right_2()
        .bottom_2()
        // Nothing of the map under it is meant.
        .occlude()
        .items_center()
        .rounded(theme.radius)
        .border_1()
        .border_color(theme.border)
        .bg(theme.popover)
        .child(step(false, AppIcon::Delete, "zoom-out", "Zoom out", "−"))
        .child(
            Button::new(part("zoom"))
                .ghost()
                .xsmall()
                .accessibility_label(format!("Zoom {level}: back to 100%"))
                .tooltip("Back to 100%")
                .child(level)
                .on_click(move |_, _, cx| to_full.update(cx, |held, cx| held.zoom_to(1., cx))),
        )
        .child(step(true, AppIcon::Add, "zoom-in", "Zoom in", "+"))
        .child(
            IconButton::in_bar_end(part("fit"), AppIcon::Maximize, "Show everything")
                .tooltip(format!("Show everything ({})", keys("0")))
                .on_click(move |_, _, cx| to_all.update(cx, |held, cx| held.go_back(false, cx))),
        )
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use std::cell::{Cell, RefCell};

    use gpui_kit::test::TestWindowExt as _;
    use gpui_kit::{AppContext as _, ScrollDelta, TestAppContext, point, px};

    use super::*;
    use crate::system::harness;

    fn orders(id: &'static str) -> SchemaMap {
        SchemaMap::new(id, orders_table())
    }

    fn tall(id: &'static str) -> SchemaMap {
        SchemaMap::new(id, tall_table(200))
    }

    fn orders_table() -> MapTable {
        MapTable::new("orders")
            .columns([MapColumn::new("id", "bigint").primary(), MapColumn::new("customer_id", "bigint"), MapColumn::new("status", "text")])
            .points_to(MapRelation::new("customers").columns([MapColumn::new("id", "bigint").primary(), MapColumn::new("name", "text")]).key("customer_id", "id"))
            .pointed_to_by(MapRelation::new("refunds").key("order_id", "id"))
    }

    /// Two of the columns are keys: the second and the hundredth.
    fn tall_table(columns: usize) -> MapTable {
        let columns = (0..columns).map(|n| match n {
            1 => MapColumn::new("centre_id", "bigint"),
            99 => MapColumn::new("reviewer_id", "bigint"),
            n => MapColumn::new(format!("c{n}"), "numeric"),
        });
        MapTable::new("budget")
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

    /// A choice belongs to a table, not to its place: it follows the table when
    /// another one arrives before it, goes with it, and comes back with it.
    #[gpui_kit::test]
    fn a_choice_follows_its_table_as_tables_come_and_go(cx: &mut TestAppContext) {
        let into = Rc::new(RefCell::new(vec!["refunds"]));
        let shown = into.clone();
        let window = harness::mount_sized(cx, 1200., 700., move |_, _| {
            let orders = MapTable::new("orders").columns([MapColumn::new("id", "bigint").primary()]);
            let orders = shown.borrow().iter().fold(orders, |map, table| map.pointed_to_by(MapRelation::new(*table).key("order_id", "id")));
            SchemaMap::new("map", orders).into_any_element()
        });
        harness::act(cx, window, |window, cx| window.click("map-in-0", cx));
        for (tables, said) in [
            (vec!["claims", "refunds"], vec!["refunds.order_id → orders.id"]),
            (vec!["claims"], vec![]),
            (vec![], vec![]),
            (vec!["claims", "returns", "refunds"], vec!["refunds.order_id → orders.id"]),
        ] {
            *into.borrow_mut() = tables;
            harness::look(cx, window, |window, _| assert_eq!(harness::labels(window), said));
        }
    }

    /// Two tables can have the same words; what is opened is told by its id.
    #[gpui_kit::test]
    fn two_tables_with_the_same_words_are_told_apart(cx: &mut TestAppContext) {
        let opened = Rc::new(RefCell::new(Vec::new()));
        let seen = opened.clone();
        let window = harness::mount_sized(cx, 1200., 700., move |_, _| {
            let seen = seen.clone();
            let logins = |id: &'static str| MapRelation::new("audit.logins").id(id).key("order_id", "id");
            let orders = MapTable::new("orders").pointed_to_by(logins("one")).pointed_to_by(logins("other"));
            SchemaMap::new("map", orders).on_open(move |id, _, _| seen.borrow_mut().push(id.to_string())).into_any_element()
        });
        harness::act(cx, window, |window, cx| window.double_click("map-in-1", cx));
        assert_eq!(*opened.borrow(), ["other"]);
    }

    /// While something is being read, or was not, the map never says that
    /// there is nothing.
    #[gpui_kit::test]
    fn what_is_not_read_is_never_said_to_be_missing(cx: &mut TestAppContext) {
        let state = Rc::new(Cell::new((MapRead::Reading, MapRead::Reading, 0)));
        let shown = state.clone();
        let window = harness::mount_sized(cx, 900., 700., move |_, _| {
            let (columns, keys, count) = shown.get();
            let names = (0..count).map(|n| MapColumn::new(format!("c{n}"), "text"));
            SchemaMap::new("map", MapTable::new("orders").columns(names).columns_read(columns).relations_read(keys)).into_any_element()
        });
        for (now, said) in [
            ((MapRead::Reading, MapRead::Reading, 0), "orders, reading columns…, reading keys…"),
            ((MapRead::Done, MapRead::Reading, 3), "orders, 3 columns, reading keys…"),
            ((MapRead::Done, MapRead::Failed, 1), "orders, 1 column, keys not read"),
            ((MapRead::Failed, MapRead::Failed, 0), "orders, columns not read, keys not read"),
            ((MapRead::Done, MapRead::Done, 0), "orders, 0 columns"),
        ] {
            state.set(now);
            harness::look(cx, window, |window, _| assert_eq!(stack_said(window), said));
        }
    }

    /// The column looked for comes to stand on the plane, lit and said; once,
    /// so that the user can scroll on from there.
    #[gpui_kit::test]
    fn a_column_looked_for_comes_into_sight_once(cx: &mut TestAppContext) {
        let finding = Rc::new(Cell::new(None::<&'static str>));
        let shown = finding.clone();
        let window = harness::mount_sized(cx, 900., 700., move |_, _| match shown.get() {
            Some(column) => tall("map").finding(column).into_any_element(),
            None => tall("map").into_any_element(),
        });
        finding.set(Some("nothing_like_it"));
        harness::look(cx, window, |window, _| assert_eq!(stack_said(window), "budget, 200 columns, 1 to 20 in sight"));
        finding.set(Some("c150"));
        harness::look(cx, window, |window, _| {
            assert_eq!(stack_said(window), "budget, 200 columns, 142 to 161 in sight");
            assert_eq!(harness::labels(window), ["budget.c150 numeric"]);
        });
        harness::act(cx, window, |window, cx| window.click("map-columns", cx));
        harness::act(cx, window, |window, cx| window.press("home", cx));
        harness::look(cx, window, |window, _| assert_eq!(stack_said(window), "budget, 200 columns, 1 to 20 in sight"));
        harness::act(cx, window, |window, cx| window.press("pagedown", cx));
        harness::look(cx, window, |window, _| assert_eq!(stack_said(window), "budget, 200 columns, 19 to 38 in sight", "two are still there"));
    }

    /// A place its owner keeps is still there after the map was out of sight.
    #[gpui_kit::test]
    fn a_kept_place_outlives_the_map_on_screen(cx: &mut TestAppContext) {
        harness::setup(cx);
        let place = cx.update(|cx| cx.new(MapPlace::new));
        let in_sight = Rc::new(Cell::new(true));
        let shown = in_sight.clone();
        let window = harness::mount_sized(cx, 900., 700., move |_, _| match shown.get() {
            true => tall("map").kept_in(&place).into_any_element(),
            false => div().into_any_element(),
        });
        harness::act(cx, window, |window, cx| window.click("map-out-1", cx));
        for now in [false, true] {
            in_sight.set(now);
            harness::look(cx, window, |window, _| assert_eq!(window.try_find("map-columns").is_some(), now));
        }
        harness::look(cx, window, |window, _| {
            assert_eq!(stack_said(window), "budget, 200 columns, 91 to 110 in sight");
            assert_eq!(harness::labels(window), ["budget.reviewer_id → staff.id"]);
        });
    }

    /// Any table draws: from no columns to a thousand, a hundred relations,
    /// names that are empty of Latin letters, endless or broken over lines.
    #[gpui_kit::test]
    fn tables_of_every_size_and_name_draw(cx: &mut TestAppContext) {
        let count = Rc::new(Cell::new(0));
        let shown = count.clone();
        let window = harness::mount_sized(cx, 1200., 900., move |_, _| {
            let long = "a_name_that_goes_on_".repeat(12);
            let names = ["id", "顧客番号", "two\nlines", &long, "ünï", "🙂"];
            let columns = |total: usize| (0..total).map(move |n| (n, total));
            let column = |(n, _): (usize, usize)| MapColumn::new(format!("{}{n}", names[n % names.len()]), format!("enum('{}')", "x,".repeat(n % 90)));
            let table = MapTable::new(long.clone()).columns(columns(shown.get()).map(column));
            let table = (0..100).fold(table, |map, n| {
                let other = MapRelation::new(format!("{}{n}", names[n % names.len()])).columns(columns(n % 7).map(column)).key("id0", "id0");
                map.points_to(other.clone()).pointed_to_by(other)
            });
            SchemaMap::new("map", table).starts_at(40).into_any_element()
        });
        for total in (0..=22).chain([1_000]) {
            count.set(total);
            harness::look(cx, window, |window, _| {
                assert!(window.find("map-out-more").label().is_some_and(|l| l.starts_with("81 more tables")), "nineteen a side and the rest");
                let said = stack_said(window);
                let counted = if total == 1 { ", 1 column".to_string() } else { format!(", {total} columns") };
                assert!(said.contains(&counted), "{total}");
            });
        }
    }

    fn bounds(window: &Window, id: &'static str) -> Bounds<Pixels> {
        window.find(id).bounds()
    }

    fn zoom_said(window: &Window) -> String {
        window.find("map-zoom").label().unwrap_or_default().to_string()
    }

    /// Whether two boxes are as far apart as said, but for a rounded pixel.
    fn moved(from: Bounds<Pixels>, to: Bounds<Pixels>, by: (f32, f32)) -> bool {
        let (x, y) = (f32::from(to.center().x - from.center().x), f32::from(to.center().y - from.center().y));
        (x - by.0).abs() <= 1.5 && (y - by.1).abs() <= 1.5
    }

    /// Dragging moves the whole map, from a table too, and then chooses
    /// nothing; a press that shakes a little is still a click.
    #[gpui_kit::test]
    fn dragging_moves_the_map_and_a_shaky_click_is_a_click(cx: &mut TestAppContext) {
        let window = harness::mount_sized(cx, 900., 600., |_, _| orders("map").into_any_element());
        let (out, stack) = harness::look(cx, window, |window, _| (bounds(window, "map-out-0"), bounds(window, "map-columns")));
        let from = out.center();
        harness::act(cx, window, |window, cx| window.drag(from, point(from.x - px(120.), from.y + px(60.)), cx));
        harness::look(cx, window, |window, _| {
            assert!(moved(out, bounds(window, "map-out-0"), (-120., 60.)) && moved(stack, bounds(window, "map-columns"), (-120., 60.)));
            assert!(harness::labels(window).is_empty(), "a drag chooses nothing");
        });
        let from = point(from.x - px(120.), from.y + px(60.));
        harness::act(cx, window, |window, cx| window.drag(from, point(from.x + px(2.), from.y + px(1.)), cx));
        harness::look(cx, window, |window, _| {
            assert!(moved(out, bounds(window, "map-out-0"), (-120., 60.)), "it stays where it is");
            assert_eq!(harness::labels(window), ["orders.customer_id → customers.id"]);
        });
    }

    /// The wheel moves the map, except over columns that scroll. A turn that
    /// scrolled them to their end stops there; the next one, begun at the end,
    /// moves the map.
    #[gpui_kit::test]
    fn the_wheel_moves_the_map_or_the_columns_never_both(cx: &mut TestAppContext) {
        let window = harness::mount_sized(cx, 900., 700., |_, _| tall("map").starts_at(178).into_any_element());
        let before = harness::look(cx, window, |window, _| bounds(window, "map-columns"));
        let down = ScrollDelta::Pixels(point(px(0.), px(-70.)));
        for _ in 0..2 {
            harness::act(cx, window, |window, cx| window.scroll("map-columns", down, cx));
            harness::look(cx, window, |window, _| {
                assert_eq!(stack_said(window), "budget, 200 columns, 181 to 200 in sight");
                assert_eq!(bounds(window, "map-columns"), before, "one turn is for the columns alone");
            });
        }
        harness::act(cx, window, |window, cx| window.hover("map-out-0", cx));
        harness::act(cx, window, |window, cx| window.scroll("map-columns", down, cx));
        harness::look(cx, window, |window, _| assert!(moved(before, bounds(window, "map-columns"), (0., -70.)), "begun at the end"));
        harness::act(cx, window, |window, cx| window.scroll("map-out-0", ScrollDelta::Pixels(point(px(30.), px(70.))), cx));
        harness::look(cx, window, |window, _| {
            assert!(moved(before, bounds(window, "map-columns"), (30., 0.)));
            assert_eq!(stack_said(window), "budget, 200 columns, 181 to 200 in sight");
        });
    }

    /// A pinch zooms toward the pointer, the buttons toward the middle, both
    /// within limits; far out tables are still there to point at and choose.
    #[gpui_kit::test]
    fn zooming_keeps_what_is_under_the_pointer(cx: &mut TestAppContext) {
        use gpui_kit::{InputEvent as _, PinchEvent};
        let window = harness::mount_sized(cx, 900., 600., |_, _| orders("map").into_any_element());
        let out = harness::look(cx, window, |window, _| {
            assert_eq!(zoom_said(window), "Zoom 100%: back to 100%");
            bounds(window, "map-out-0")
        });
        harness::act(cx, window, |window, cx| {
            window.hover("map-out-0", cx);
            window.dispatch_event(PinchEvent { position: out.center(), delta: 0.5, ..Default::default() }.to_platform_input(), cx);
        });
        harness::look(cx, window, |window, _| {
            assert_eq!(zoom_said(window), "Zoom 150%: back to 100%");
            let near = bounds(window, "map-out-0");
            assert!(moved(out, near, (0., 0.)) && near.size.height > out.size.height * 1.4);
        });
        for _ in 0..12 {
            harness::act(cx, window, |window, cx| window.click("map-zoom-out", cx));
        }
        harness::look(cx, window, |window, _| assert_eq!(zoom_said(window), "Zoom 35%: back to 100%"));
        harness::act(cx, window, |window, cx| window.click("map-fit", cx));
        harness::act(cx, window, |window, cx| window.click("map-zoom-out", cx));
        harness::act(cx, window, |window, cx| window.click("map-zoom-out", cx));
        harness::act(cx, window, |window, cx| window.click("map-zoom-out", cx));
        harness::look(cx, window, |window, _| assert_eq!(zoom_said(window), "Zoom 50%: back to 100%"));
        harness::act(cx, window, |window, cx| window.click("map-in-0", cx));
        harness::look(cx, window, |window, _| assert_eq!(harness::labels(window), ["refunds.order_id → orders.id", "refunds, order_id → id"]));
    }

    /// However far the user went, there is a way back in sight, and nothing
    /// tells it when it isn't needed.
    #[gpui_kit::test]
    fn there_is_a_way_back_from_anywhere(cx: &mut TestAppContext) {
        let window = harness::mount_sized(cx, 900., 600., |_, _| orders("map").into_any_element());
        let before = harness::look(cx, window, |window, _| {
            assert!(window.try_find("map-back").is_none());
            bounds(window, "map-columns")
        });
        let away = |window: &mut Window, cx: &mut App| {
            for _ in 0..4 {
                window.drag(point(px(20.), px(20.)), point(px(880.), px(560.)), cx);
            }
        };
        harness::act(cx, window, away);
        harness::act(cx, window, |window, cx| window.click("map-back", cx));
        harness::look(cx, window, |window, _| {
            assert!(moved(before, bounds(window, "map-columns"), (0., 0.)));
            assert!(window.try_find("map-back").is_none());
        });
        harness::act(cx, window, away);
        harness::act(cx, window, |window, cx| window.click("map-fit", cx));
        harness::look(cx, window, |window, _| assert!(moved(before, bounds(window, "map-columns"), (0., 0.))));
    }

    /// The keyboard moves and zooms the map, and a table it comes to is
    /// brought into sight.
    #[gpui_kit::test]
    fn the_keyboard_moves_the_map_and_finds_tables_out_of_sight(cx: &mut TestAppContext) {
        let window = harness::mount_sized(cx, 900., 600., |_, _| orders("map").into_any_element());
        let secondary = if cfg!(target_os = "macos") { "cmd" } else { "ctrl" };
        let before = harness::look(cx, window, |window, _| bounds(window, "map-columns"));
        // On the empty grid: the map has the keyboard.
        harness::act(cx, window, |window, cx| window.click_at("map-grid", point(px(450.), px(40.)), cx));
        harness::act(cx, window, |window, cx| window.press("right", cx));
        harness::look(cx, window, |window, _| assert!(moved(before, bounds(window, "map-columns"), (-64., 0.))));
        harness::act(cx, window, |window, cx| window.press(&format!("{secondary}-="), cx));
        harness::look(cx, window, |window, _| assert_eq!(zoom_said(window), "Zoom 125%: back to 100%"));
        harness::act(cx, window, |window, cx| window.press(&format!("{secondary}-0"), cx));
        harness::look(cx, window, |window, _| assert!(moved(before, bounds(window, "map-columns"), (0., 0.))));
        harness::act(cx, window, |window, cx| {
            for _ in 0..3 {
                window.drag(point(px(20.), px(20.)), point(px(880.), px(560.)), cx);
            }
            window.press("tab", cx);
        });
        harness::look(cx, window, |window, _| {
            let (grid, table) = (bounds(window, "map-grid"), bounds(window, "map-out-0"));
            let ids = ["map-grid", "map-out-0", "map-in-0", "map-zoom-out", "map-zoom", "map-zoom-in", "map-fit", "map-back"];
            let focused: Vec<_> = ids.into_iter().filter(|id| window.try_find(*id).is_some_and(|e| e.focused() == Some(true))).collect();
            let inside = table.left() >= grid.left() && table.right() <= grid.right() && table.top() >= grid.top() && table.bottom() <= grid.bottom();
            assert!(inside, "map-out-0 {table:?} in map-grid {grid:?}, the keyboard is on {focused:?}");
        });
    }

    /// Moving and zooming only place and paint: a table of a thousand columns
    /// and a hundred relations is laid out once, and again only for other
    /// columns in sight, another choice or another table.
    #[gpui_kit::test]
    fn moving_the_map_lays_nothing_out_again(cx: &mut TestAppContext) {
        harness::setup(cx);
        let place = cx.update(|cx| cx.new(MapPlace::new));
        let big = || {
            let relation = |n| MapRelation::new(format!("t{n}")).key("c2", "id");
            Rc::new((0..100).fold(tall_table(1_000), |table, n| table.pointed_to_by(relation(n))))
        };
        let table = Rc::new(RefCell::new(big()));
        let (shown, kept) = (table.clone(), place.clone());
        let window = harness::mount_sized(cx, 1200., 800., move |_, _| SchemaMap::new("map", shown.borrow().clone()).kept_in(&kept).into_any_element());
        let plans = |cx: &mut TestAppContext| {
            harness::look(cx, window, |_, _| ());
            place.read_with(cx, |place, _| place.plans)
        };
        assert_eq!(plans(cx), 1);
        harness::act(cx, window, |window, cx| window.drag(point(px(600.), px(20.)), point(px(500.), px(90.)), cx));
        harness::act(cx, window, |window, cx| window.scroll("map-out-0", ScrollDelta::Pixels(point(px(20.), px(-30.))), cx));
        harness::act(cx, window, |window, cx| window.click("map-zoom-in", cx));
        harness::act(cx, window, |window, cx| window.press("left", cx));
        harness::act(cx, window, |window, cx| window.click("map-fit", cx));
        // Among so many tables the columns are too small to scroll until near.
        harness::act(cx, window, |window, cx| window.click("map-zoom", cx));
        assert_eq!(plans(cx), 1, "only placed and painted");
        harness::act(cx, window, |window, cx| window.scroll("map-columns", ScrollDelta::Pixels(point(px(0.), px(-25.))), cx));
        assert_eq!(plans(cx), 2, "other columns");
        harness::act(cx, window, |window, cx| window.click("map-out-1", cx));
        assert_eq!(plans(cx), 3, "a choice");
        *table.borrow_mut() = big();
        assert_eq!(plans(cx), 4, "another table");
    }

    /// The map fills any pane, the table in the middle and never too small to
    /// read at first; a small one shows a part of it.
    #[gpui_kit::test]
    fn the_first_sight_is_readable_in_any_pane(cx: &mut TestAppContext) {
        // Two of its three layers stand over the plane: its box is half a
        // layer higher than its middle.
        for (wide, tall, zoom, higher) in [(1400., 900., "100%", 11.), (700., 500., "89%", 9.8), (260., 220., "75%", 8.25)] {
            let window = harness::mount_sized(cx, wide, tall, |_, _| orders("map").into_any_element());
            harness::look(cx, window, |window, _| {
                let (grid, stack) = (bounds(window, "map-grid"), bounds(window, "map-columns"));
                assert_eq!((grid.size.width, grid.size.height), (px(wide), px(tall)));
                assert!(moved(grid, stack, (0., -higher)));
                assert_eq!(zoom_said(window), format!("Zoom {zoom}: back to 100%"));
            });
        }
    }

    /// The pointer on a column says it in full under the map; on a top face or
    /// on "3 more above" there is no column to say.
    #[gpui_kit::test]
    fn the_column_under_the_pointer_is_said_in_full(cx: &mut TestAppContext) {
        let window = harness::mount_sized(cx, 900., 700., |_, _| tall("map").starts_at(3).into_any_element());
        // The middle of the block's box: the ninth layer, under the words over
        // the columns.
        harness::act(cx, window, |window, cx| window.hover("map-columns", cx));
        harness::look(cx, window, |window, _| assert_eq!(harness::labels(window), ["budget.c10 numeric"]));
        harness::act(cx, window, |window, cx| window.scroll("map-columns", ScrollDelta::Pixels(point(px(0.), px(-25.))), cx));
        harness::look(cx, window, |window, _| assert_eq!(harness::labels(window), ["budget.c11 numeric"], "the row stays under the pointer, the columns move"));
        // A related table's middle is on its top face.
        harness::act(cx, window, |window, cx| window.hover("map-out-0", cx));
        harness::look(cx, window, |window, _| assert!(harness::labels(window).is_empty()));
    }

    /// A tall table shows twenty columns at a time: the wheel over it scrolls
    /// them and stops at the ends, nothing else moves, and choosing a table
    /// brings its key column to stand on the plane, or as near as the ends
    /// allow.
    #[gpui_kit::test]
    fn a_tall_tables_columns_scroll_in_place(cx: &mut TestAppContext) {
        let window = harness::mount_sized(cx, 900., 700., |_, _| tall("map").starts_at(94).into_any_element());
        let before = harness::look(cx, window, |window, _| {
            assert_eq!(stack_said(window), "budget, 200 columns, 95 to 114 in sight");
            (window.find("map-columns").bounds(), window.find("map-out-0").bounds())
        });
        harness::act(cx, window, |window, cx| window.scroll("map-columns", ScrollDelta::Pixels(point(px(0.), px(-70.))), cx));
        harness::look(cx, window, |window, _| {
            assert_eq!(stack_said(window), "budget, 200 columns, 98 to 117 in sight");
            assert_eq!((window.find("map-columns").bounds(), window.find("map-out-0").bounds()), before, "only the columns moved");
        });
        harness::act(cx, window, |window, cx| window.scroll("map-columns", ScrollDelta::Pixels(point(px(0.), px(-90_000.))), cx));
        harness::look(cx, window, |window, _| assert_eq!(stack_said(window), "budget, 200 columns, 181 to 200 in sight"));
        harness::act(cx, window, |window, cx| window.click("map-out-0", cx));
        harness::look(cx, window, |window, _| assert_eq!(stack_said(window), "budget, 200 columns, 1 to 20 in sight", "centre_id is the second column"));
        harness::act(cx, window, |window, cx| window.click("map-out-1", cx));
        harness::look(cx, window, |window, _| assert_eq!(stack_said(window), "budget, 200 columns, 91 to 110 in sight", "reviewer_id, the hundredth, is the last over the plane"));
    }

    /// Of forty tables each has a place, all in sight at ⌘0; of more on a side
    /// than it has places for, the last one says how many are left and asks
    /// for the list.
    #[gpui_kit::test]
    fn every_table_has_a_place_and_the_last_stands_for_the_rest(cx: &mut TestAppContext) {
        let many = |into: usize| {
            let named = |n| MapRelation::new(format!("t{n}")).key("order_id", "id");
            let points_to = |n| MapRelation::new(format!("o{n}")).key("customer_id", "id");
            let table = (1..3).fold(orders_table(), |map, n| map.points_to(points_to(n)));
            (1..into).fold(table, |map, n| map.pointed_to_by(named(n)))
        };
        let window = harness::mount_sized(cx, 1150., 700., move |_, _| SchemaMap::new("map", many(37)).into_any_element());
        harness::act(cx, window, |window, cx| window.click("map-fit", cx));
        harness::look(cx, window, |window, _| {
            let grid = bounds(window, "map-grid");
            let ids = (0..3).map(|n| format!("map-out-{n}")).chain((0..37).map(|n| format!("map-in-{n}")));
            for id in ids {
                let table = window.find(gpui_kit::ElementId::Name(id.clone().into())).bounds();
                let inside = table.left() >= grid.left() && table.right() <= grid.right() && table.top() >= grid.top() && table.bottom() <= grid.bottom();
                assert!(inside, "{id} {table:?} in {grid:?}");
            }
            assert!(window.try_find("map-in-more").is_none() && window.try_find("map-out-more").is_none());
            assert!(zoom_said(window).starts_with("Zoom 35%"));
        });
        let asked = Rc::new(RefCell::new(Vec::new()));
        let seen = asked.clone();
        let window = harness::mount_sized(cx, 1300., 700., move |_, _| {
            let seen = seen.clone();
            SchemaMap::new("map", many(50)).on_more(move |side, _, _| seen.borrow_mut().push(side)).into_any_element()
        });
        harness::act(cx, window, |window, cx| window.click("map-fit", cx));
        harness::look(cx, window, |window, _| {
            assert_eq!(window.find("map-in-0").label(), Some("refunds: its order_id points to id"), "the first keeps its place");
            assert!(window.try_find("map-in-35").is_some() && window.try_find("map-in-36").is_none());
            assert_eq!(window.find("map-in-more").label(), Some("14 more tables that point to it: show the list"));
        });
        harness::act(cx, window, |window, cx| window.click("map-in-more", cx));
        assert_eq!(*asked.borrow(), [Side::In]);
    }
}
