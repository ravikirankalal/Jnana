//! `MapPlace`: where the user is in a map, and what dragging, the wheel, a
//! pinch and the keys make of it.
//!
//! The rules:
//! - Dragging moves the map from anywhere, also from a table; under four
//!   pixels it is still a click, and after that it never is one.
//! - The wheel moves the map. It scrolls the columns only while the pointer
//!   was moved onto them by hand: a map that slides under a still pointer goes
//!   on sliding.
//! - A turn of the wheel stays with what it began on. Columns that reach their
//!   end stop there; only the next turn, begun at the end, moves the map.
//! - Nothing glides: what the hand does is all that happens.
//!
//! Not here: the numbers of moving and zooming (`sight`), what is drawn
//! (`paint`), the elements that hear these events (`schema_map`).

use std::rc::Rc;
use std::time::{Duration, Instant};

use gpui_kit::{Bounds, Context, FocusHandle, Keystroke, Pixels, Point, ScrollEvent, SharedString, TouchPhase, point, px};

use super::plan::{LAYER, Plan, Pointed, WINDOW};
use super::sight::{Frame, LEAST, MOST, Pane, Sight, WORDS, Wanted};
use super::{MapTable, Side};

/// How far the pointer goes, in pixels, before a press is a drag.
const DRAG: f32 = 4.;
/// The next turn of the wheel within this time, and near the same spot, is
/// the same turn.
const ONE_TURN: Duration = Duration::from_millis(400);
const SAME_SPOT: f32 = 8.;
/// How far an arrow key moves the map, in pixels.
const ARROW: f32 = 64.;
/// The wheel's travel for a zoom by e, in pixels: a notch is about a fifth.
const ZOOM_TRAVEL: f32 = 300.;

/// The map as last drawn: what events are measured against.
#[derive(Clone, Copy)]
pub(super) struct Shown {
    pub bounds: Bounds<Pixels>,
    pub pane: Pane,
    /// How far the map reaches to each side.
    pub half: (f32, f32),
    pub sight: Sight,
}

impl Shown {
    /// A design pixel on screen.
    pub fn scale(&self) -> f32 {
        self.sight.zoom * self.pane.base
    }

    /// Where the middle table's middle is on screen; on a whole device pixel,
    /// or level words would tremble as the map moves.
    pub fn origin(&self, device: f32) -> Point<Pixels> {
        let (middle, scale) = (self.bounds.center(), self.scale());
        let whole = |v: Pixels| px((f32::from(v) * device).round() / device);
        point(whole(middle.x - px(self.sight.at.0 * scale)), whole(middle.y - px(self.sight.at.1 * scale)))
    }

    fn from_middle(&self, position: Point<Pixels>) -> (f32, f32) {
        let middle = self.bounds.center();
        (f32::from(position.x - middle.x), f32::from(position.y - middle.y))
    }
}

/// The left button is down.
#[derive(Clone, Copy)]
struct Press {
    from: Point<Pixels>,
    sight: Sight,
}

/// The turn of the wheel under way.
#[derive(Clone, Copy)]
struct Turn {
    columns: bool,
    at: Point<Pixels>,
    last: Instant,
}

fn apart(a: Point<Pixels>, b: Point<Pixels>) -> f32 {
    f32::from(a.x - b.x).hypot(f32::from(a.y - b.y))
}

/// Where the user is in a map: what of it is in sight and how near, the
/// columns in sight, the table chosen, the keyboard's focus. The map keeps one
/// itself for as long as it is drawn; an owner whose map goes out of sight and
/// comes back holds its own and gives it to
/// [`SchemaMap::kept_in`](super::SchemaMap::kept_in).
pub struct MapPlace {
    /// Drawn before: `starts_at` and `choosing` count no more.
    pub(super) drawn: bool,
    wanted: Wanted,
    shown: Option<Shown>,
    /// The first column in sight.
    pub(super) top: usize,
    /// The part of a layer the wheel has turned and not yet scrolled.
    rest: f32,
    /// By its id, never its place: tables come and go as they are read. The
    /// side is unknown until a table chosen by the owner is there.
    pub(super) chosen: Option<(Option<Side>, SharedString)>,
    /// The column last brought into sight by `finding`.
    pub(super) found: Option<SharedString>,
    /// What the pointer was moved onto; nothing once the map moves under it.
    pub(super) pointed: Option<Pointed>,
    press: Option<Press>,
    dragged: bool,
    turn: Option<Turn>,
    /// The keyboard on the columns, and on the plane itself.
    pub(super) columns_focus: FocusHandle,
    pub(super) plane_focus: FocusHandle,
    /// What had the keyboard at the last draw.
    pub(super) had_focus: Option<SharedString>,
    planned: Option<Planned>,
    looked: Option<Looked>,
    /// How often a plan was made, for the test that moving makes none.
    #[cfg(test)]
    pub(super) plans: usize,
}

/// The last plan and all it was made from. A `MapTable` never changes, and it
/// is held here, so the same `Rc` is the same table: nothing can be out of
/// date without one of these being another.
struct Planned {
    table: Rc<MapTable>,
    top: usize,
    chosen: Option<(Side, usize)>,
    plan: Rc<Plan>,
}

/// The column last looked for in a table, and which it is.
struct Looked {
    table: Rc<MapTable>,
    name: SharedString,
    at: Option<usize>,
}

impl MapPlace {
    /// The plan of `table` with the columns from `top` in sight; the last one
    /// where it was made from the same.
    pub(super) fn plan(&mut self, table: &Rc<MapTable>, top: usize, chosen: Option<(Side, usize)>) -> Rc<Plan> {
        if let Some(last) = &self.planned
            && Rc::ptr_eq(&last.table, table)
            && (last.top, last.chosen) == (top, chosen)
        {
            return last.plan.clone();
        }
        #[cfg(test)]
        {
            self.plans += 1;
        }
        let plan = Rc::new(Plan::new(table, top, chosen));
        self.planned = Some(Planned { table: table.clone(), top, chosen, plan: plan.clone() });
        plan
    }

    /// Which column of `table` is called `name`.
    pub(super) fn look_for(&mut self, table: &Rc<MapTable>, name: Option<&SharedString>) -> Option<usize> {
        let name = name?;
        if let Some(last) = &self.looked
            && Rc::ptr_eq(&last.table, table)
            && last.name == *name
        {
            return last.at;
        }
        let at = table.columns.iter().position(|column| column.name == *name);
        self.looked = Some(Looked { table: table.clone(), name: name.clone(), at });
        at
    }

    pub fn new(cx: &mut Context<Self>) -> Self {
        Self {
            drawn: false,
            wanted: Wanted::First,
            shown: None,
            top: 0,
            rest: 0.,
            chosen: None,
            found: None,
            pointed: None,
            press: None,
            dragged: false,
            turn: None,
            // Tracked only by columns that scroll.
            columns_focus: cx.focus_handle().tab_stop(true),
            plane_focus: cx.focus_handle(),
            had_focus: None,
            planned: None,
            looked: None,
            #[cfg(test)]
            plans: 0,
        }
    }

    /// Settles what a draw shows. `reveal` is brought into sight, readable.
    pub(super) fn draw(&mut self, bounds: Bounds<Pixels>, pane: Pane, half: (f32, f32), reveal: Option<Frame>) -> Shown {
        let mut sight = self.wanted.sight(half, pane);
        if let Some(frame) = reveal {
            let near = if sight.zoom < WORDS { Sight { zoom: 1., ..sight } } else { sight };
            let revealed = near.revealing(frame, pane);
            if revealed != sight {
                sight = revealed;
                self.wanted = Wanted::This(sight);
            }
        }
        let shown = Shown { bounds, pane, half, sight };
        self.shown = Some(shown);
        shown
    }

    fn go(&mut self, sight: Sight, cx: &mut Context<Self>) {
        self.wanted = Wanted::This(sight);
        if let Some(shown) = &mut self.shown {
            // The next event may come before the next draw.
            shown.sight = sight;
        }
        self.pointed = None;
        cx.notify();
    }

    fn slide(&mut self, by: (f32, f32), cx: &mut Context<Self>) {
        if let Some(shown) = self.shown {
            self.go(shown.sight.moved(by, shown.half, shown.pane.base), cx);
        }
    }

    /// Zooms by `times`, the point under `position` staying there.
    pub(super) fn zoom(&mut self, times: f32, position: Point<Pixels>, cx: &mut Context<Self>) {
        if let Some(shown) = self.shown {
            let sight = shown.sight.zoomed(shown.sight.zoom * times, shown.from_middle(position), shown.half, shown.pane.base);
            self.go(sight, cx);
        }
    }

    /// Zooms to `zoom`, the pane's middle staying there.
    pub(super) fn zoom_to(&mut self, zoom: f32, cx: &mut Context<Self>) {
        if let Some(shown) = self.shown {
            self.go(shown.sight.zoomed(zoom, (0., 0.), shown.half, shown.pane.base), cx);
        }
    }

    /// One step nearer, or out.
    pub(super) fn step(&mut self, nearer: bool, cx: &mut Context<Self>) {
        if let Some(shown) = self.shown {
            self.zoom_to(shown.sight.step(nearer), cx);
        }
    }

    /// Everything in sight, or (`first`) the middle table as at first.
    pub(super) fn go_back(&mut self, first: bool, cx: &mut Context<Self>) {
        self.wanted = if first { Wanted::First } else { Wanted::All };
        self.pointed = None;
        cx.notify();
    }

    /// The map's own keys, for an owner that has the keyboard itself: the
    /// arrows and Page Up and Down move it, ⌘+, ⌘− (Ctrl elsewhere) zoom and
    /// ⌘0 brings everything back into sight. Whether it was one of them.
    pub fn key(&mut self, keys: &Keystroke, cx: &mut Context<Self>) -> bool {
        let held = keys.modifiers;
        if held.secondary(cx) && !held.alt {
            match keys.key.as_str() {
                "=" | "+" => self.step(true, cx),
                "-" | "_" => self.step(false, cx),
                "0" => self.go_back(false, cx),
                _ => return false,
            }
            return true;
        }
        if held.control || held.alt || held.shift || held.platform {
            return false;
        }
        let page = self.shown.map_or(0., |shown| shown.pane.tall * 0.8);
        match keys.key.as_str() {
            "left" => self.slide((ARROW, 0.), cx),
            "right" => self.slide((-ARROW, 0.), cx),
            "up" => self.slide((0., ARROW), cx),
            "down" => self.slide((0., -ARROW), cx),
            "pageup" => self.slide((0., page), cx),
            "pagedown" => self.slide((0., -page), cx),
            _ => return false,
        }
        true
    }

    pub(super) fn press(&mut self, position: Point<Pixels>) {
        self.dragged = false;
        self.press = self.shown.map(|shown| Press { from: position, sight: shown.sight });
    }

    pub(super) fn release(&mut self, cx: &mut Context<Self>) {
        if self.press.take().is_some() && self.dragged {
            cx.notify();
        }
    }

    pub(super) fn is_dragging(&self) -> bool {
        self.press.is_some() && self.dragged
    }

    /// The press that ends now, or ended last, moved the map: not a click.
    pub(super) fn was_dragged(&self) -> bool {
        self.dragged
    }

    /// The pointer moved to `position`, onto `pointed`.
    pub(super) fn point_at(&mut self, position: Point<Pixels>, pressed: bool, pointed: Option<Pointed>, cx: &mut Context<Self>) {
        if self.turn.is_some_and(|turn| apart(turn.at, position) >= SAME_SPOT) {
            self.turn = None;
        }
        if !pressed {
            // Let go where nobody saw it.
            self.press = None;
        }
        if let (Some(press), Some(shown)) = (self.press, self.shown) {
            if self.dragged || apart(press.from, position) >= DRAG {
                self.dragged = true;
                let by = (f32::from(position.x - press.from.x), f32::from(position.y - press.from.y));
                self.go(press.sight.moved(by, shown.half, shown.pane.base), cx);
            }
        } else if self.pointed != pointed {
            self.pointed = pointed;
            cx.notify();
        }
    }

    /// The wheel or two fingers, over a table of `total` columns that do
    /// (`scrolls`) or don't scroll.
    pub(super) fn wheel(&mut self, event: &ScrollEvent, line: Pixels, scrolls: bool, total: usize, cx: &mut Context<Self>) {
        let Some(shown) = self.shown else { return };
        let delta = event.delta.pixel_delta(line);
        let (mut x, mut y) = (f32::from(delta.x), f32::from(delta.y));
        if event.modifiers.secondary(cx) {
            self.zoom((y / ZOOM_TRAVEL).exp(), event.position, cx);
            return;
        }
        if event.modifiers.shift && x == 0. {
            (x, y) = (y, 0.);
        }
        if event.touch_phase == TouchPhase::Started {
            self.turn = None;
        }
        if x == 0. && y == 0. {
            return;
        }
        // The executor's clock: a test's stands still on a busy machine.
        let now = cx.background_executor().now();
        let same = self.turn.filter(|turn| now.duration_since(turn.last) < ONE_TURN && apart(turn.at, event.position) < SAME_SPOT);
        let columns = same.map_or_else(
            || {
                self.rest = 0.;
                let last = total.saturating_sub(WINDOW);
                let more = if y > 0. { self.top.min(last) > 0 } else { self.top < last };
                let on_them = self.pointed.is_some_and(|pointed| pointed.block.is_none());
                scrolls && shown.sight.zoom >= WORDS && on_them && y.abs() >= x.abs() && more
            },
            |turn| turn.columns,
        );
        self.turn = Some(Turn { columns, at: event.position, last: now });
        if columns {
            self.rest -= y / (LAYER * shown.scale());
            let whole = self.rest.trunc();
            self.rest -= whole;
            self.scroll(whole as isize, total, cx);
        } else {
            self.slide((x, y), cx);
        }
    }

    /// Scrolls the columns by `by` layers, inside `total` of them.
    pub(super) fn scroll(&mut self, by: isize, total: usize, cx: &mut Context<Self>) {
        let last = total.saturating_sub(WINDOW);
        let top = self.top.min(last).saturating_add_signed(by).min(last);
        if top != self.top {
            self.top = top;
            cx.notify();
        }
    }
}

/// Whether there is a step left from `zoom`.
pub(super) fn can_step(zoom: f32, nearer: bool) -> bool {
    if nearer { zoom < MOST - 0.01 } else { zoom > LEAST + 0.01 }
}
