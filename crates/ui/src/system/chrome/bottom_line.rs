//! BottomLine: the line under a tab's results (phase 23, lifted from the
//! table tab's paging line, Q22-7): what the grid holds ("1,204 rows",
//! "4 groups · double-click one to see its rows"), Load more and Load all
//! while there is more, and an end slot on the right for the tab's own
//! control (its Activity toggle). One line for the table tab and the query
//! tab, so both read the same. Where the whole hint doesn't fit, the short
//! one is shown, when there is one.

use std::rc::Rc;

use gpui_kit::base::ElementExt as _;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::{ActiveTheme as _, Sizable as _, h_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{AnyElement, App, ClickEvent, InteractiveElement as _, IntoElement, ParentElement as _, RenderOnce, SharedString, Styled as _, TestSupportExt as _, Window, px, rems};

use crate::system::chrome::room::{keep_width, last_width, words_width};
use crate::system::{OnClick, words};

/// Whether there is more to load, and how.
#[derive(Clone, Default)]
pub enum Paging {
    /// Everything is here (or nothing can be loaded).
    #[default]
    None,
    /// A load is under way: "Loading…".
    Loading,
    /// More rows on the server: "Load 500 more · Load all".
    More {
        /// "Load 500 more".
        more: SharedString,
        on_more: OnClick,
        /// Load all's tooltip ("Asks first above 100,000 rows").
        all_hint: Option<SharedString>,
        on_all: OnClick,
    },
}

impl Paging {
    pub fn more(
        more: impl Into<SharedString>,
        on_more: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
        all_hint: Option<SharedString>,
        on_all: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        Paging::More { more: more.into(), on_more: Rc::new(on_more), all_hint, on_all: Rc::new(on_all) }
    }
}

#[derive(IntoElement)]
pub struct BottomLine {
    count: Option<SharedString>,
    hint: Option<SharedString>,
    short: Option<SharedString>,
    paging: Paging,
    end: Option<AnyElement>,
}

impl BottomLine {
    pub fn new() -> Self {
        Self { count: None, hint: None, short: None, paging: Paging::None, end: None }
    }

    /// The hint's short form, shown where the whole one doesn't fit.
    pub fn short_hint(mut self, short: Option<SharedString>) -> Self {
        self.short = short;
        self
    }

    /// What the grid holds: "1 row", "1,204 rows", "4 groups". None
    /// without a grid (a load that failed, was refused or waits).
    pub fn count(mut self, count: Option<SharedString>) -> Self {
        self.count = count;
        self
    }

    /// Words after the count: "double-click one to see its rows".
    pub fn hint(mut self, hint: Option<SharedString>) -> Self {
        self.hint = hint;
        self
    }

    pub fn paging(mut self, paging: Paging) -> Self {
        self.paging = paging;
        self
    }

    /// The tab's own control on the right (its Activity toggle).
    pub fn end(mut self, end: Option<AnyElement>) -> Self {
        self.end = end;
        self
    }

    /// The words the line says: "1,204 rows · Load 500 more · Load all".
    pub fn text(&self) -> String {
        let mut parts: Vec<String> = self.count.iter().map(|c| c.to_string()).collect();
        parts.extend(self.hint.iter().map(|h| h.to_string()));
        match &self.paging {
            Paging::None => {}
            Paging::Loading => parts.push("Loading…".into()),
            Paging::More { more, .. } => {
                parts.push(more.to_string());
                parts.push("Load all".into());
            }
        }
        parts.join(" · ")
    }
}

impl Default for BottomLine {
    fn default() -> Self {
        Self::new()
    }
}

/// One of the line's links: a compact ghost button in the link colour.
fn link(id: &'static str, label: SharedString, on_click: OnClick, cx: &App) -> Button {
    Button::new(id).ghost().compact().text_color(cx.theme().link).xsmall().label(label).on_click(move |e, w, cx| on_click(e, w, cx))
}

impl RenderOnce for BottomLine {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = cx.theme().clone();
        let more = !matches!(self.paging, Paging::None);
        // The words' room, as the last frame gave it.
        let (width, room) = last_width("paging-words-width".into(), window, cx);
        let hint = match (&self.short, room) {
            (Some(short), Some(room)) => {
                let need = words_width(&self.text(), window, cx) + rems(0.5).to_pixels(window.rem_size());
                if need > room && room > px(0.) { Some(short.clone()) } else { self.hint.clone() }
            }
            _ => self.hint.clone(),
        };
        let counted = self.count.is_some();
        // In a narrow pane the words give way; the end's commands don't.
        let left = h_flex()
            .flex_1()
            .min_w_0()
            .on_prepaint(keep_width(width))
            .overflow_hidden()
            .whitespace_nowrap()
            .gap_1p5()
            .items_center()
            .children(self.count.map(|c| words(c).id("paging-count")))
            .when_some(hint, |this, hint| this.when(counted, |this| this.child("·")).child(words(hint).id("paging-hint")))
            .when(more, |this| this.child("·"))
            .map(|this| match self.paging {
                Paging::None => this,
                Paging::Loading => this.child(words("Loading…").id("paging-loading")),
                Paging::More { more, on_more, all_hint, on_all } => {
                    let all = link("load-all", "Load all".into(), on_all, cx);
                    let all = match all_hint {
                        Some(h) => all.tooltip(h),
                        None => all,
                    };
                    this.child(link("load-more", more, on_more, cx)).child("·").child(all)
                }
            });
        h_flex()
            .id("paging")
            .test_support()
            .flex_none()
            // 28 px, as the board's line; taller only where the end's words
            // need a second one, growing up into the results above.
            .min_h(rems(1.8667))
            .py(rems(0.1333))
            .gap_2()
            .px_3()
            .justify_between()
            .items_center()
            .text_xs()
            .text_color(theme.muted_foreground)
            .bg(theme.tab_bar)
            .border_t_1()
            .border_color(theme.border)
            .child(left)
            // The end keeps its width while the words can give way (they
            // have none of their own); past that its own words wrap.
            .child(h_flex().min_w_0().justify_end().items_center().children(self.end))
    }
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;

    use gpui_kit::test::TestWindowExt as _;
    use gpui_kit::{TestAppContext, div};

    use super::*;
    use crate::system::harness;

    #[test]
    fn it_says_the_count_then_what_can_load() {
        assert_eq!(BottomLine::new().count(Some("1,204 rows".into())).text(), "1,204 rows");
        assert_eq!(BottomLine::new().count(Some("4 groups".into())).hint(Some("double-click one to see its rows".into())).text(), "4 groups · double-click one to see its rows");
        assert_eq!(BottomLine::new().count(Some("500 rows".into())).paging(Paging::Loading).text(), "500 rows · Loading…");
        let more = Paging::more("Load 500 more", |_, _, _| {}, None, |_, _, _| {});
        assert_eq!(BottomLine::new().count(Some("500 rows".into())).paging(more).text(), "500 rows · Load 500 more · Load all");
        assert_eq!(BottomLine::new().text(), "", "no grid: only its end");
    }

    /// Where the whole hint doesn't fit, the short one is said.
    #[gpui_kit::test]
    fn a_narrow_line_says_the_short_hint(cx: &mut TestAppContext) {
        const LONG: &str = "was paid · Tab right · ↵ below · Esc undo, and a great many more words than a thin pane holds";
        let window = harness::mount_sized(cx, 240., 80., |_, _| BottomLine::new().count(Some("3 rows".into())).hint(Some(LONG.into())).short_hint(Some("was paid · Esc".into())).into_any_element());
        for _ in 0..3 {
            harness::look(cx, window, |_, _| {});
        }
        harness::look(cx, window, |window, _| {
            let said = harness::labels(window);
            assert!(said.iter().any(|l| l == "was paid · Esc") && !said.iter().any(|l| l == LONG), "{said:?}");
        });
    }

    #[gpui_kit::test]
    fn its_links_load_and_its_end_is_drawn(cx: &mut TestAppContext) {
        let (more, all) = (Rc::new(Cell::new(0)), Rc::new(Cell::new(0)));
        let (m, a) = (more.clone(), all.clone());
        let window = harness::mount(cx, move |_, _| {
            let (m, a) = (m.clone(), a.clone());
            BottomLine::new()
                .count(Some("500 rows".into()))
                .paging(Paging::more("Load 500 more", move |_, _, _| m.set(m.get() + 1), Some("Asks first above 100,000 rows".into()), move |_, _, _| a.set(a.get() + 1)))
                .end(Some(div().id("the-end").test_support().child("Activity").into_any_element()))
                .into_any_element()
        });
        harness::look(cx, window, |window, _| {
            assert!(window.try_find("paging").is_some() && window.try_find("the-end").is_some());
            assert!(harness::labels(window).contains(&"500 rows".to_string()), "{:?}", harness::labels(window));
        });
        harness::act(cx, window, |window, cx| window.click("load-more", cx));
        harness::look(cx, window, |_, _| {});
        harness::act(cx, window, |window, cx| window.click("load-all", cx));
        assert_eq!((more.get(), all.get()), (1, 1));
    }
}
