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

use std::collections::HashSet;
use std::rc::Rc;

use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::{ActiveTheme as _, h_flex, v_flex};
use gpui_kit::{
    AnyElement, App, ClickEvent, Context, Entity, FocusHandle, HitboxBehavior, InteractiveElement as _, IntoElement, MouseMoveEvent, ParentElement as _, Rems, RenderOnce, Role,
    SharedString, StatefulInteractiveElement as _, Styled as _, Window, canvas, div, prelude::FluentBuilder as _, relative, rems,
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

/// Where the user is in a map: the columns in sight, the table chosen, the
/// keyboard's focus. The map keeps one itself for as long as it is drawn; an
/// owner whose map goes out of sight and comes back holds its own and gives it
/// to [`SchemaMap::kept_in`].
pub struct MapPlace {
    /// Drawn before: `starts_at` and `choosing` count no more.
    drawn: bool,
    /// The first column in sight.
    top: usize,
    /// The part of a layer the wheel has turned and not yet scrolled.
    rest: f32,
    /// By its id, never its place: tables come and go as they are read. The
    /// side is unknown until a table chosen by the owner is there.
    chosen: Option<(Option<Side>, SharedString)>,
    /// The column last brought into sight by `finding`.
    found: Option<SharedString>,
    pointed: Option<Pointed>,
    /// The pointer moved onto the stack and is still there.
    over: bool,
    focus: FocusHandle,
}

impl MapPlace {
    pub fn new(cx: &mut Context<Self>) -> Self {
        Self { drawn: false, top: 0, rest: 0., chosen: None, found: None, pointed: None, over: false, focus: cx.focus_handle() }
    }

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
    columns_read: MapRead,
    relations_read: MapRead,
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
            columns_read: MapRead::Done,
            relations_read: MapRead::Done,
            first: 0,
            chosen: None,
            finding: None,
            place: None,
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

    /// The width it takes with the relations it has.
    pub fn width(&self) -> Rems {
        rems(2. * Plan::new(self, 0, None).half.0 / 15.)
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
            let relations = self.side(side);
            relations.iter().take(placed(relations.len()).0).position(|r| *r.id == *id).map(|ix| (side, ix))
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
        let total = self.columns.len();
        let found_at = self.finding.as_ref().and_then(|name| self.columns.iter().position(|c| c.name == *name));
        // Once for each column looked for, and only when it is there: after
        // that the user scrolls. No notify: this draw shows it.
        if held.read(cx).found != self.finding && (found_at.is_some() || self.finding.is_none()) {
            let (found, top) = (self.finding.clone(), found_at.map(|at| self.standing(at)));
            held.update(cx, |held, _| {
                held.found = found;
                held.top = top.unwrap_or(held.top);
            });
        }
        let (top, chosen, pointed, over, focus) = {
            let held = held.read(cx);
            let chosen = held.chosen.as_ref().and_then(|(side, id)| self.place_of(*side, id));
            (held.top, chosen, held.pointed, held.over, held.focus.clone())
        };
        let plan = Plan::new(&self, top, chosen);
        let (in_first, in_shown) = window_of(total, top);
        // What the pointer was on may have gone since it last moved.
        let pointed = pointed.and_then(|pointed| plan.still(pointed));
        let found = found_at.filter(|at| (in_first..in_first + in_shown).contains(at));
        let found = found.map(|at| Pointed { block: None, column: Some(at - in_first + usize::from(plan.scrolls)) });
        let pointed = pointed.filter(|p| p.column.is_some()).or(found).or(pointed);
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
            let table = which.map(|ix| self.side(side)[ix].id.clone());
            // The focus stays with the table when it moves to another place:
            // Enter must never open one that wasn't focused.
            let focus_of = part(&match &table {
                Some(id) => format!("{prefix}-focus-of-{id}"),
                None => format!("{prefix}-focus-more"),
            });
            let own_focus = window.use_keyed_state(focus_of, cx, |_, cx| cx.focus_handle()).read(cx).clone();
            if own_focus.is_focused(window) {
                marked.focused = Some((side, which));
            }
            let (for_click, for_key) = (held.clone(), self.on_open.clone());
            let to_the_plane = which.map(|ix| self.bring_to_the_plane((side, ix), top));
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
                        match &table {
                            Some(table) => {
                                for_click.update(cx, |held, cx| {
                                    held.chosen = Some((Some(side), table.clone()));
                                    held.top = to_the_plane.unwrap_or(held.top);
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
            .aria_label(format!("{}, {}{place}{}", self.table, self.columns_counted(), self.relations_unread().map(|w| format!(", {w}")).unwrap_or_default()))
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
                    // A long type leaves the choice its room.
                    .child(div().min_w_0().max_w(relative(0.6)).children(pointed_said)),
            )
    }
}

#[cfg(test)]
mod tests {
    use std::cell::{Cell, RefCell};

    use gpui_kit::test::TestWindowExt as _;
    use gpui_kit::{AppContext as _, ScrollDelta, TestAppContext, point, px};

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

    /// A choice belongs to a table, not to its place: it follows the table when
    /// another one arrives before it, goes with it, and comes back with it.
    #[gpui_kit::test]
    fn a_choice_follows_its_table_as_tables_come_and_go(cx: &mut TestAppContext) {
        let into = Rc::new(RefCell::new(vec!["refunds"]));
        let shown = into.clone();
        let window = harness::mount_sized(cx, 1200., 700., move |_, _| {
            let map = SchemaMap::new("map", "orders").columns([MapColumn::new("id", "bigint").primary()]);
            shown.borrow().iter().fold(map, |map, table| map.pointed_to_by(MapRelation::new(*table).key("order_id", "id"))).into_any_element()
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
            let map = SchemaMap::new("map", "orders").pointed_to_by(logins("one")).pointed_to_by(logins("other"));
            map.on_open(move |id, _, _| seen.borrow_mut().push(id.to_string())).into_any_element()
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
            SchemaMap::new("map", "orders").columns(names).columns_read(columns).relations_read(keys).into_any_element()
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
        harness::look(cx, window, |window, _| assert_eq!(stack_said(window), "budget, 200 columns, 1 to 12 in sight"));
        finding.set(Some("c150"));
        harness::look(cx, window, |window, _| {
            assert_eq!(stack_said(window), "budget, 200 columns, 146 to 157 in sight");
            assert_eq!(harness::labels(window), ["budget.c150 numeric"]);
        });
        harness::act(cx, window, |window, cx| window.click("map-columns", cx));
        harness::act(cx, window, |window, cx| window.press("home", cx));
        harness::look(cx, window, |window, _| assert_eq!(stack_said(window), "budget, 200 columns, 1 to 12 in sight"));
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
            assert_eq!(stack_said(window), "budget, 200 columns, 95 to 106 in sight");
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
            let map = SchemaMap::new("map", long.clone()).columns(columns(shown.get()).map(column)).starts_at(40);
            (0..100)
                .fold(map, |map, n| {
                    let other = MapRelation::new(format!("{}{n}", names[n % names.len()])).columns(columns(n % 7).map(column)).key("id0", "id0");
                    map.points_to(other.clone()).pointed_to_by(other)
                })
                .into_any_element()
        });
        for total in (0..=16).chain([1_000]) {
            count.set(total);
            harness::look(cx, window, |window, _| {
                assert!(window.find("map-out-more").label().is_some_and(|l| l.starts_with("96 more tables")));
                let said = stack_said(window);
                let counted = if total == 1 { ", 1 column".to_string() } else { format!(", {total} columns") };
                assert!(said.contains(&counted), "{total}");
            });
        }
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
