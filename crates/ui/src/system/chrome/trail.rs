//! Trail: the tables a table tab went through by its foreign keys, in words,
//! each stop a way back (board `foreign-keys`): "orders status = 'held' ›
//! customers id = 118 › refunds customer_id = 118". The stop on show is in
//! ink; those behind it, and those ahead after going back, are quiet buttons.
//!
//! One line. Where it doesn't fit, the other stops lose their condition
//! first; then the first stop, the one before and the one on show stay, and
//! the rest wait in a menu at their place.
//!
//! Not here: what a stop keeps (rows, scroll, selection) and going to one
//! (the table tab's), the path of the table on show (the app's path row), and
//! the filter itself, which can be changed (`Chip`, in `QueryBar`).

use std::rc::Rc;

use gpui_kit::base::{ElementExt as _, TestSupportExt as _};
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::menu::PopupMenuItem;
use gpui_kit::component::{ActiveTheme as _, Icon, Sizable as _, h_flex};
use gpui_kit::{
    AnyElement, App, FontWeight, InteractiveElement as _, IntoElement, ParentElement as _, Pixels, RenderOnce, SharedString, StatefulInteractiveElement as _,
    Styled as _, Window, px, rems,
};

use crate::AppIcon;
use crate::system::chrome::room::{keep_width, last_width, words_width};
use crate::system::{IconButton, words};

/// What a stop takes beside its words (rem): its own padding, the chevron
/// before it and the gaps.
const STOP_EXTRA: f32 = 2.4;

type OnGo = Rc<dyn Fn(usize, &mut Window, &mut App)>;

/// One table on the way.
#[derive(Clone)]
pub struct TrailStop {
    table: SharedString,
    rows: Option<SharedString>,
}

impl TrailStop {
    pub fn new(table: impl Into<SharedString>) -> Self {
        Self { table: table.into(), rows: None }
    }

    /// Which of its rows it shows: its condition ("id = 118"), or "3 filters".
    /// Without it: all of them.
    pub fn rows(mut self, rows: impl Into<SharedString>) -> Self {
        self.rows = Some(rows.into());
        self
    }

    fn said(&self) -> SharedString {
        match &self.rows {
            Some(rows) => format!("{} {rows}", self.table).into(),
            None => self.table.clone(),
        }
    }
}

/// How much of the trail is drawn.
#[derive(Clone, Copy, PartialEq)]
enum Shape {
    Whole,
    /// Only the stop on show keeps its condition.
    Names,
    /// The first, the one before and the one on show; the rest in menus.
    Folded,
}

#[derive(IntoElement)]
pub struct Trail {
    id: SharedString,
    stops: Vec<TrailStop>,
    at: usize,
    on_go: OnGo,
}

impl Trail {
    /// `at` is the stop on show (0: where the tab started); `on_go` is given
    /// the stop chosen. `id` is unique per trail; stop `n` is `{id}-stop-{n}`,
    /// a menu of stops left out `{id}-more-{first of them}`.
    pub fn new(id: impl Into<SharedString>, at: usize, on_go: impl Fn(usize, &mut Window, &mut App) + 'static) -> Self {
        Self { id: id.into(), stops: Vec::new(), at, on_go: Rc::new(on_go) }
    }

    /// The next stop, from the first.
    pub fn stop(mut self, stop: TrailStop) -> Self {
        self.stops.push(stop);
        self
    }

    fn kept(&self, ix: usize, shape: Shape) -> bool {
        shape != Shape::Folded || ix == 0 || ix == self.at || ix + 1 == self.at
    }

    fn has_rows(&self, ix: usize, shape: Shape) -> bool {
        shape == Shape::Whole || ix == self.at
    }

    fn width(&self, shape: Shape, window: &mut Window, cx: &App) -> Pixels {
        let rem = window.rem_size();
        let mut total = px(0.);
        for (ix, stop) in self.stops.iter().enumerate() {
            let said = if self.has_rows(ix, shape) { stop.said() } else { stop.table.clone() };
            total += words_width(&said, window, cx) + rems(STOP_EXTRA).to_pixels(rem);
        }
        total
    }

    /// The most that fits `room`.
    fn shape(&self, room: Option<Pixels>, window: &mut Window, cx: &App) -> Shape {
        let Some(room) = room.filter(|r| *r > px(0.)) else { return Shape::Whole };
        [Shape::Whole, Shape::Names].into_iter().find(|s| self.width(*s, window, cx) <= room).unwrap_or(Shape::Folded)
    }

    fn draw_stop(&self, ix: usize, shape: Shape, cx: &App) -> AnyElement {
        let theme = cx.theme();
        let stop = &self.stops[ix];
        let id = SharedString::from(format!("{}-stop-{ix}", self.id));
        let shown = ix == self.at;
        let table = words(stop.table.clone()).id(SharedString::from(format!("{id}-table"))).truncate();
        let table = if shown { table.font_weight(FontWeight::SEMIBOLD).text_color(theme.foreground) } else { table.text_color(theme.muted_foreground) };
        let rows = stop
            .rows
            .clone()
            .filter(|_| self.has_rows(ix, shape))
            .map(|rows| words(rows).id(SharedString::from(format!("{id}-rows"))).min_w_0().truncate().text_color(theme.muted_foreground));
        let line = h_flex().min_w_0().gap_1p5().items_center().child(table).children(rows);
        if shown {
            return line.id(id).test_support().aria_label(SharedString::from(format!("{}, shown", stop.said()))).flex_initial().px_1().into_any_element();
        }
        let way = if ix < self.at { "Back to" } else { "Forward to" };
        let said = SharedString::from(format!("{way} {}", stop.said()));
        let on_go = self.on_go.clone();
        Button::new(id)
            .ghost()
            .compact()
            .xsmall()
            .min_w_0()
            .tooltip(said.clone())
            .accessibility_label(said)
            .child(line)
            .on_click(move |_, window, cx| on_go(ix, window, cx))
            .into_any_element()
    }

    /// The stops `from..to`, left out of the line, in a menu.
    fn draw_menu(&self, from: usize, to: usize) -> AnyElement {
        let left_out: Vec<(usize, SharedString)> = (from..to).map(|ix| (ix, self.stops[ix].said())).collect();
        let on_go = self.on_go.clone();
        let label = if to - from == 1 { "1 more table".to_string() } else { format!("{} more tables", to - from) };
        IconButton::new(format!("{}-more-{from}", self.id), AppIcon::More, label)
            .dropdown_menu(move |mut menu, _, _| {
                for (ix, said) in &left_out {
                    let (ix, on_go) = (*ix, on_go.clone());
                    menu = menu.item(PopupMenuItem::new(said.clone()).on_click(move |_, window, cx| on_go(ix, window, cx)));
                }
                menu
            })
            .into_any_element()
    }
}

impl RenderOnce for Trail {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let (width, room) = last_width(SharedString::from(format!("{}-room", self.id)), window, cx);
        let shape = self.shape(room, window, cx);
        let muted = cx.theme().muted_foreground;
        let mut parts: Vec<AnyElement> = Vec::new();
        let mut ix = 0;
        while ix < self.stops.len() {
            if ix > 0 {
                parts.push(Icon::new(AppIcon::Forward).xsmall().flex_none().text_color(muted).into_any_element());
            }
            if self.kept(ix, shape) {
                parts.push(self.draw_stop(ix, shape, cx));
                ix += 1;
            } else {
                let to = (ix..self.stops.len()).find(|n| self.kept(*n, shape)).unwrap_or(self.stops.len());
                parts.push(self.draw_menu(ix, to));
                ix = to;
            }
        }
        h_flex()
            .id(self.id.clone())
            .test_support()
            .aria_label("Followed by foreign key")
            .flex_none()
            .w_full()
            // A bar like the query line under it.
            .h(crate::BAR_HEIGHT)
            // The stops' words start on the query's line below.
            .px_2()
            .gap_0p5()
            .items_center()
            .overflow_hidden()
            .whitespace_nowrap()
            .text_xs()
            .child(h_flex().flex_1().min_w_0().overflow_hidden().gap_0p5().items_center().on_prepaint(keep_width(width)).children(parts))
    }
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;

    use gpui_kit::TestAppContext;
    use gpui_kit::test::TestWindowExt as _;

    use super::*;
    use crate::system::harness;

    fn walk(id: &'static str, at: usize, went: Rc<Cell<Option<usize>>>) -> Trail {
        Trail::new(id, at, move |ix, _, _| went.set(Some(ix)))
            .stop(TrailStop::new("orders").rows("status = 'held'"))
            .stop(TrailStop::new("customers").rows("id = 118"))
            .stop(TrailStop::new("refunds").rows("customer_id = 118"))
            .stop(TrailStop::new("employees").rows("id = 7"))
    }

    /// The words drawn, in alphabetical order.
    fn said(window: &Window) -> Vec<String> {
        let mut words = harness::labels(window);
        words.sort();
        words
    }

    /// Each stop is said with its rows; the one on show is no button, the
    /// others go where they say, back and forward.
    #[gpui_kit::test]
    fn each_stop_is_a_way_back(cx: &mut TestAppContext) {
        let went = Rc::new(Cell::new(None));
        let seen = went.clone();
        let window = harness::mount_sized(cx, 900., 60., move |_, _| walk("trail", 2, seen.clone()).into_any_element());
        harness::look(cx, window, |_, _| {});
        harness::look(cx, window, |window, _| {
            assert_eq!(said(window), ["customer_id = 118", "customers", "employees", "id = 118", "id = 7", "orders", "refunds", "status = 'held'"]);
            assert!(window.find("trail-stop-0").bounds().right() <= window.find("trail-stop-1").bounds().left(), "in the order walked");
            assert_eq!(window.find("trail-stop-1").label(), Some("Back to customers id = 118"));
            assert_eq!(window.find("trail-stop-2").label(), Some("refunds customer_id = 118, shown"));
            assert_eq!(window.find("trail-stop-3").label(), Some("Forward to employees id = 7"));
        });
        harness::act(cx, window, |window, cx| window.click("trail-stop-0", cx));
        assert_eq!(went.get(), Some(0));
        harness::look(cx, window, |_, _| {});
        harness::act(cx, window, |window, cx| window.click("trail-stop-3", cx));
        assert_eq!(went.get(), Some(3));
    }

    #[gpui_kit::test]
    fn it_is_a_bar_high(cx: &mut TestAppContext) {
        let window = harness::mount_sized(cx, 600., 60., |_, _| walk("trail", 3, Rc::default()).into_any_element());
        harness::look(cx, window, |window, _| assert_eq!(window.find("trail").bounds().size.height, crate::BAR_HEIGHT));
    }

    /// Narrow, the other stops lose their conditions; narrower, the middle
    /// ones go to a menu. The stop on show keeps its own.
    #[gpui_kit::test]
    fn a_narrow_trail_keeps_the_stop_on_show(cx: &mut TestAppContext) {
        let drawn = |cx: &mut TestAppContext, width: f32| {
            let window = harness::mount_sized(cx, width, 60., |_, _| walk("trail", 3, Rc::default()).into_any_element());
            for _ in 0..3 {
                harness::look(cx, window, |_, _| {});
            }
            harness::look(cx, window, |window, _| (said(window), window.try_find("trail-more-1").is_some()))
        };
        let (names, menu) = drawn(cx, 460.);
        assert_eq!(names, ["customers", "employees", "id = 7", "orders", "refunds"]);
        assert!(!menu, "every table still has its place");
        let (folded, menu) = drawn(cx, 270.);
        assert_eq!(folded, ["employees", "id = 7", "orders", "refunds"]);
        assert!(menu, "customers waits in the menu");
    }
}
