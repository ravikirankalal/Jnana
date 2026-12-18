//! ActivityRunRow: one run in a tab's docked Activity (phase 23, lifted
//! from the activity crate's row, so a query tab and a table tab show runs
//! the same way and Messages can go): the run's [`QueryRow`] (who ran it,
//! the SQL, the outcome in its tone, the time), its ⋯, and what the server
//! said while it ran folded under it (notices, "UPDATE 41", an error as the
//! server wrote it) in mono: the first [`SERVER_FOLDED`] lines until the row
//! is selected. Selected, the caller's details follow.

use std::rc::Rc;

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::{ActiveTheme as _, Sizable as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, App, ClickEvent, InteractiveElement as _, IntoElement, MouseButton, MouseDownEvent, ParentElement as _, Pixels, Point, RenderOnce,
    SharedString, StatefulInteractiveElement as _, Styled as _, TestSupportExt as _, Window, div, rems,
};

use super::{OnClick, words};
use crate::{AppIcon, QueryRow};

/// What the server said shows this many lines until the row is selected.
pub const SERVER_FOLDED: usize = 3;

/// Opens the row's menu at a point (its ⋯, or a right click).
type OnMenu = Rc<dyn Fn(Point<Pixels>, &mut Window, &mut App)>;

#[derive(IntoElement)]
pub struct ActivityRunRow {
    ix: usize,
    query: QueryRow,
    server: Vec<SharedString>,
    selected: bool,
    on_select: Option<OnClick>,
    on_menu: Option<OnMenu>,
    details: Option<AnyElement>,
}

impl ActivityRunRow {
    /// Row `ix` of the list (its ids derive from it), drawing `query`.
    pub fn new(ix: usize, query: QueryRow) -> Self {
        Self { ix, query, server: Vec::new(), selected: false, on_select: None, on_menu: None, details: None }
    }

    /// What the server said, one line each, as it said it ("NOTICE: …",
    /// "DETAIL: …", "UPDATE 41", "ERROR: …").
    pub fn server(mut self, lines: Vec<SharedString>) -> Self {
        self.server = lines;
        self
    }

    /// Selected: every server line, then the details.
    pub fn selected(mut self, selected: bool) -> Self {
        self.selected = selected;
        self
    }

    pub fn on_select(mut self, handler: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static) -> Self {
        self.on_select = Some(Rc::new(handler));
        self
    }

    /// Its ⋯ and a right click open the row's menu at that point.
    pub fn on_menu(mut self, handler: impl Fn(Point<Pixels>, &mut Window, &mut App) + 'static) -> Self {
        self.on_menu = Some(Rc::new(handler));
        self
    }

    /// Under the row while it is selected.
    pub fn details(mut self, details: Option<AnyElement>) -> Self {
        self.details = details;
        self
    }

    /// The server lines shown, and the fold line after them ("2 more ·
    /// select the row to see them").
    pub fn shown_server(&self) -> (Vec<SharedString>, Option<String>) {
        let folded = self.server.len().saturating_sub(SERVER_FOLDED);
        if self.selected || folded == 0 {
            return (self.server.clone(), None);
        }
        (self.server.iter().take(SERVER_FOLDED).cloned().collect(), Some(format!("{folded} more · select the row to see them")))
    }
}

impl RenderOnce for ActivityRunRow {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = cx.theme().clone();
        let ix = self.ix;
        let (lines, fold) = self.shown_server();
        let server = (!lines.is_empty()).then(|| {
            v_flex()
                .id(("activity-notices", ix))
                .pl(rems(2.4))
                .pr_3()
                .pb_1p5()
                .gap_0p5()
                .text_xs()
                .font_family(theme.mono_font_family.clone())
                .text_color(theme.muted_foreground)
                .children(lines.into_iter().enumerate().map(move |(i, line)| words(line).id(SharedString::from(format!("activity-notice-{ix}-{i}"))).whitespace_normal()))
                .children(fold.map(|f| words(f).id(SharedString::from(format!("activity-notices-more-{ix}")))))
        });
        let more = self.on_menu.clone().map(|menu| {
            Button::new(("activity-more", ix)).ghost().xsmall().icon(AppIcon::More).mt_1().on_click(move |e: &ClickEvent, window, cx| {
                cx.stop_propagation();
                menu(e.position(), window, cx);
            })
        });
        let on_select = self.on_select;
        let on_menu = self.on_menu;
        v_flex()
            .id(("activity-row", ix))
            .test_support()
            .w_full()
            .border_b_1()
            .border_color(theme.border)
            .when_some(on_select, |row, f| row.on_click(move |e, w, cx| f(e, w, cx)))
            .when_some(on_menu, |row, f| row.on_mouse_down(MouseButton::Right, move |e: &MouseDownEvent, w, cx| f(e.position, w, cx)))
            .child(h_flex().w_full().items_start().child(div().flex_1().min_w_0().child(self.query)).children(more))
            .children(server)
            .children(self.details.filter(|_| self.selected))
    }
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;

    use gpui_kit::TestAppContext;
    use gpui_kit::test::TestWindowExt as _;

    use super::*;
    use crate::system::harness;

    fn lines(n: usize) -> Vec<SharedString> {
        (1..=n).map(|i| SharedString::from(format!("NOTICE: step {i}"))).collect()
    }

    #[test]
    fn the_server_folds_until_the_row_is_selected() {
        let row = |n, selected| ActivityRunRow::new(0, QueryRow::new("q", "select 1")).server(lines(n)).selected(selected).shown_server();
        assert_eq!(row(2, false), (lines(2), None), "few lines: all shown");
        let (shown, fold) = row(5, false);
        assert_eq!((shown.len(), fold.as_deref()), (3, Some("2 more · select the row to see them")));
        assert_eq!(row(5, true), (lines(5), None), "selected: every line");
    }

    #[gpui_kit::test]
    fn it_shows_what_the_server_said_and_selects(cx: &mut TestAppContext) {
        let picked = Rc::new(Cell::new(0));
        let p = picked.clone();
        let window = harness::mount(cx, move |_, _| {
            let p = p.clone();
            ActivityRunRow::new(4, QueryRow::new("q", "update orders set status = 'shipped'"))
                .server(vec!["UPDATE 41".into()])
                .on_select(move |_, _, _| p.set(p.get() + 1))
                .into_any_element()
        });
        harness::look(cx, window, |window, _| assert!(harness::labels(window).contains(&"UPDATE 41".to_string()), "{:?}", harness::labels(window)));
        harness::act(cx, window, |window, cx| window.click(("activity-row", 4usize), cx));
        assert_eq!(picked.get(), 1, "a click on the row selects it");
    }
}
