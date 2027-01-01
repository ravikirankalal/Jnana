//! ResultStrip: the tab row of a tab's output (phase 29, board
//! `result-tabs`): Activity pinned first, then one quiet segment per result,
//! each led by its statement's number and named, with the tabs out of view
//! counted at either end. The Activity tab carries the run's state, so it is
//! seen from a result tab too. Left and Right cross between Activity and the
//! results. A result opened from Activity stays until closed (board
//! `activity-open`): its tab has a close button, which a middle click on the
//! tab stands for, and neither chooses the tab.
//!
//! The screen shortens names, counts what is out of view (from the scroll
//! handle it gives) and says what the row draws.
//!
//! Not here: what a tab shows (the screen's: `LogBlock`s, the grid), the
//! line under the results, and the window's tab bar.

use std::rc::Rc;

use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::tab::{Tab, TabBar};
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::{ActiveTheme as _, Icon, Sizable as _, h_flex};
use gpui_kit::{
    AnyElement, App, InteractiveElement as _, IntoElement, KeyDownEvent, ParentElement as _, RenderOnce, Role, ScrollHandle, SharedString, StatefulInteractiveElement as _, Styled as _, Window, div,
    prelude::FluentBuilder as _, rems,
};

use crate::system::{AgentMark, CountBadge, HiddenTabsChip, IconButton, MarkKind, StateMark, StripSide, Tone, tabular_figures};
use crate::AppIcon;

type OnClose = Rc<dyn Fn(usize, &mut Window, &mut App)>;
type OnSelect = Rc<dyn Fn(usize, &mut Window, &mut App)>;
type OnPage = Rc<dyn Fn(bool, &mut Window, &mut App)>;

/// One result, as the row says it.
pub struct ResultItem {
    /// The statement's number in the file (the gutter's); `None` for a view
    /// without rows (the plan).
    number: Option<usize>,
    name: SharedString,
    /// The name before the screen cut it.
    whole: Option<SharedString>,
    rows: Option<usize>,
    more: bool,
    agent: Option<SharedString>,
    edits: bool,
    as_of: Option<SharedString>,
    closable: bool,
}

impl ResultItem {
    pub fn new(number: usize, name: impl Into<SharedString>) -> Self {
        Self { number: Some(number), name: name.into(), whole: None, rows: None, more: false, agent: None, edits: false, as_of: None, closable: false }
    }

    /// It stays until closed: a close button after its words (with the row's
    /// [`ResultStrip::on_close`]).
    pub fn closable(mut self) -> Self {
        self.closable = true;
        self
    }

    /// What its close button is called: "Close Refund totals, from 18:42".
    pub fn close_words(&self) -> String {
        let name = self.whole.as_ref().unwrap_or(&self.name);
        match &self.as_of {
            Some(time) => format!("Close {name}, from {time}"),
            None => format!("Close {name}"),
        }
    }

    /// A tab that is not a statement's result (the plan).
    pub fn view(name: impl Into<SharedString>) -> Self {
        Self { number: None, ..Self::new(0, name) }
    }

    /// The whole name, when the one shown is cut: what the tooltip says.
    pub fn whole(mut self, name: impl Into<SharedString>) -> Self {
        self.whole = Some(name.into());
        self
    }

    pub fn rows(mut self, rows: usize) -> Self {
        self.rows = Some(rows);
        self
    }

    /// The server has more rows than were fetched.
    pub fn more(mut self) -> Self {
        self.more = true;
        self
    }

    /// An agent ran it.
    pub fn agent(mut self, name: impl Into<SharedString>) -> Self {
        self.agent = Some(name.into());
        self
    }

    /// It holds edits not yet committed.
    pub fn edits(mut self) -> Self {
        self.edits = true;
        self
    }

    /// Rows kept from an earlier run, and when they were read.
    pub fn as_of(mut self, time: impl Into<SharedString>) -> Self {
        self.as_of = Some(time.into());
        self
    }

    fn count(&self) -> Option<String> {
        self.rows.map(|rows| if self.more { format!("{rows}+") } else { rows.to_string() })
    }

    /// Everything the tab says, in words: its name and tooltip.
    pub fn words(&self) -> String {
        let mut words = match self.number {
            Some(n) => format!("Statement {n}"),
            None => String::new(),
        };
        let mut add = |part: &str| {
            if !words.is_empty() {
                words.push_str(", ");
            }
            words.push_str(part);
        };
        let name = self.whole.as_ref().unwrap_or(&self.name);
        if self.number.is_none_or(|n| *name != format!("Statement {n}")) {
            add(name);
        }
        if let Some(rows) = self.rows {
            add(&match (self.more, rows) {
                (true, 1) => "more than 1 row".to_string(),
                (true, _) => format!("more than {rows} rows"),
                (false, 1) => "1 row".to_string(),
                (false, _) => format!("{rows} rows"),
            });
        }
        if let Some(time) = &self.as_of {
            add(&format!("kept from {time}"));
        }
        if self.edits {
            add("uncommitted edits");
        }
        if let Some(agent) = &self.agent {
            add(&format!("run by {agent}"));
        }
        words
    }
}

/// Activity and the results.
#[derive(IntoElement)]
pub struct ResultStrip {
    id: SharedString,
    selected: usize,
    statements: usize,
    running: bool,
    failed: bool,
    unseen: usize,
    items: Vec<ResultItem>,
    hidden: (usize, usize),
    scroll: Option<ScrollHandle>,
    on_page: Option<OnPage>,
    trailing: Option<AnyElement>,
    on_close: Option<OnClose>,
    on_select: OnSelect,
}

impl ResultStrip {
    /// `selected`: 0 is Activity, `n` the `n`th tab given; `on_select` is
    /// told the same numbering.
    pub fn named(id: impl Into<SharedString>, selected: usize, on_select: impl Fn(usize, &mut Window, &mut App) + 'static) -> Self {
        Self {
            id: id.into(),
            selected,
            statements: 0,
            running: false,
            failed: false,
            unseen: 0,
            items: Vec::new(),
            hidden: (0, 0),
            scroll: None,
            on_page: None,
            trailing: None,
            on_close: None,
            on_select: Rc::new(on_select),
        }
    }

    /// What closing a [`ResultItem::closable`] tab does; told the tab's
    /// number, as `on_select` is.
    pub fn on_close(mut self, on_close: impl Fn(usize, &mut Window, &mut App) + 'static) -> Self {
        self.on_close = Some(Rc::new(on_close));
        self
    }

    /// How many statements Activity holds.
    pub fn statements(mut self, statements: usize) -> Self {
        self.statements = statements;
        self
    }

    /// A statement is running.
    pub fn running(mut self) -> Self {
        self.running = true;
        self
    }

    /// Something in Activity failed or was refused and has not been seen.
    pub fn failed(mut self) -> Self {
        self.failed = true;
        self
    }

    /// Entries added to Activity since it was last looked at.
    pub fn unseen(mut self, entries: usize) -> Self {
        self.unseen = entries;
        self
    }

    pub fn item(mut self, item: ResultItem) -> Self {
        self.items.push(item);
        self
    }

    /// Results not in view before and after the ones shown.
    pub fn hidden(mut self, before: usize, after: usize) -> Self {
        self.hidden = (before, after);
        self
    }

    /// Where the results' row is scrolled to: the screen keeps it, to count
    /// what is out of view and to bring a tab into view.
    pub fn scroll(mut self, scroll: &ScrollHandle) -> Self {
        self.scroll = Some(scroll.clone());
        self
    }

    /// What a count at either end does: `true` pages toward the end.
    pub fn on_page(mut self, on_page: impl Fn(bool, &mut Window, &mut App) + 'static) -> Self {
        self.on_page = Some(Rc::new(on_page));
        self
    }

    /// What the screen keeps at the row's right end.
    pub fn trailing(mut self, trailing: impl IntoElement) -> Self {
        self.trailing = Some(trailing.into_any_element());
        self
    }
}

impl RenderOnce for ResultStrip {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = cx.theme().clone();
        let id = self.id.clone();
        let part = |suffix: &str| SharedString::from(format!("{id}-{suffix}"));
        let muted = theme.muted_foreground;
        let small = move |text: String| div().text_xs().text_color(muted).font_features(tabular_figures()).child(text);

        let state = if self.running { Some((MarkKind::Running, "running")) } else if self.failed { Some((MarkKind::Failed, "failed")) } else { None };
        let mut activity_words = String::from("Activity");
        if self.statements > 0 {
            activity_words.push_str(&format!(", {} statement{}", self.statements, if self.statements == 1 { "" } else { "s" }));
        }
        if self.unseen > 0 {
            activity_words.push_str(&format!(", {} new", self.unseen));
        }
        if let Some((_, word)) = state {
            activity_words.push_str(&format!(", {word}"));
        }
        let said = match self.selected {
            0 => format!("{activity_words} selected"),
            n => self.items.get(n - 1).map_or_else(|| "No tab selected".to_string(), |item| format!("{} selected", item.words())),
        };

        let count = self.items.len();
        let on_activity = self.on_select.clone();
        let new = (self.unseen > 0).then(|| CountBadge::new(self.unseen).in_row().owned_by(&part("activity")));
        let activity = TabBar::new(part("activity"))
            .segmented()
            .small()
            .when(self.selected == 0, |bar| bar.selected_index(0))
            .on_click(move |_, window, cx| on_activity(0, window, cx))
            .child(
                Tab::new()
                    .aria_label(activity_words)
                    .child(
                        h_flex()
                            .gap_1p5()
                            .items_center()
                            .child(Icon::new(AppIcon::Activity).small())
                            .child(div().text_sm().child("Activity"))
                            .children(new)
                            .children(state.map(|(kind, _)| StateMark::new(kind).tight())),
                    )
                    // Either arrow goes on to the results, which follow in the
                    // tab order.
                    .on_key_down(move |e: &KeyDownEvent, window, cx| {
                        if count > 0 && !e.keystroke.modifiers.modified() && matches!(e.keystroke.key.as_str(), "left" | "right") {
                            cx.stop_propagation();
                            window.focus_next(cx);
                        }
                    }),
            );

        let selected = self.selected;
        let on_result = self.on_select.clone();
        let scroll = self.scroll.clone();
        let on_close = self.on_close.clone();
        let tabs = self.items.into_iter().enumerate().map(|(ix, item)| {
            let words = item.words();
            let tip = SharedString::from(words.clone());
            let close = on_close.clone().filter(|_| item.closable);
            let close_button = close.clone().map(|close| {
                IconButton::new(format!("{id}-close-{ix}"), AppIcon::Close, item.close_words()).on_click(move |_, window, cx| {
                    // Closing a tab does not choose it.
                    cx.stop_propagation();
                    close(ix + 1, window, cx)
                })
            });
            let number = item.number.map(|n| small(n.to_string()));
            let content = h_flex()
                .id(SharedString::from(format!("{id}-tab-{ix}")))
                .test_support()
                .gap_1p5()
                .items_center()
                .children(item.agent.clone().map(|agent| AgentMark::new(SharedString::from(format!("{id}-agent-{ix}")), agent).xsmall()))
                .children(number)
                .child(div().max_w(rems(12.)).truncate().text_sm().child(item.name.clone()))
                .children(item.as_of.clone().map(|time| div().flex_none().text_xs().text_color(Tone::Warning.fg(cx)).child(format!("from {time}"))))
                .children(item.count().map(small))
                .children(item.edits.then(|| StateMark::new(MarkKind::Uncommitted).tight()))
                .children(close_button);
            let scroll = scroll.clone();
            Tab::new()
                .aria_label(words)
                // In the label's place: as a suffix it stood behind the
                // empty label's own padding.
                .child(content)
                .tooltip(move |window, cx| Tooltip::new(tip.clone()).build(window, cx))
                .when_some(close, |tab, close| {
                    tab.on_aux_click(move |e, window, cx| {
                        if e.is_middle_click() {
                            cx.stop_propagation();
                            close(ix + 1, window, cx)
                        }
                    })
                })
                // The list moves the focus itself; here the row follows it,
                // and Left from the first result goes back to Activity.
                .on_key_down(move |e: &KeyDownEvent, window, cx| {
                    if e.keystroke.modifiers.modified() {
                        return;
                    }
                    let to = match e.keystroke.key.as_str() {
                        "left" if ix == 0 => {
                            cx.stop_propagation();
                            window.focus_prev(cx);
                            return;
                        }
                        "left" => ix - 1,
                        "right" => (ix + 1) % count,
                        "home" => 0,
                        "end" => count - 1,
                        _ => return,
                    };
                    if let Some(scroll) = &scroll {
                        scroll.scroll_to_item(to);
                    }
                })
        });
        let results = TabBar::new(part("results"))
            .segmented()
            .small()
            .when_some(self.scroll.as_ref(), |bar, scroll| bar.track_scroll(scroll))
            .when(selected > 0 && selected <= count, |bar| bar.selected_index(selected - 1))
            .on_click(move |ix, window, cx| on_result(*ix + 1, window, cx))
            .children(tabs);

        let (before, after) = self.hidden;
        let on_page = self.on_page.clone();
        let chip = |suffix: &str, side: StripSide, hidden: usize| {
            let chip = HiddenTabsChip::new(part(suffix), side, hidden);
            match on_page.clone() {
                Some(on_page) => chip.on_click(move |_, window, cx| on_page(side == StripSide::Right, window, cx)),
                None => chip,
            }
        };
        h_flex()
            .id(part("value"))
            .test_support()
            .role(Role::Label)
            .aria_label(said)
            .w_full()
            // Short of room the commands take a second line: the tabs keep a
            // tab's width, and nothing is cut.
            .flex_wrap()
            .gap_2()
            .px_2()
            .py_0p5()
            // A bar like its neighbours, to the pixel.
            .min_h(crate::BAR_HEIGHT)
            .items_center()
            .border_b_1()
            .border_color(theme.border)
            .child(div().flex_none().child(activity))
            .children((before > 0).then(|| chip("before", StripSide::Left, before)))
            .when(count > 0, |row| {
                // It takes what the others leave and counts 7 rem toward the
                // line; the tabs inside are only as wide as they are.
                row.child(h_flex().id(part("tabs")).test_support().flex_1().min_w(rems(7.)).overflow_hidden().child(div().min_w_0().overflow_hidden().child(results)))
            })
            .children((after > 0).then(|| chip("after", StripSide::Right, after)))
            .children(self.trailing.map(|trailing| div().flex_none().ml_auto().child(trailing)))
    }
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;

    use gpui_kit::test::{TestQueryExt as _, TestWindowExt as _};
    use gpui_kit::{AnyElement, TestAppContext};

    use super::*;
    use crate::system::harness;

    fn strip(picked: Rc<RefCell<Vec<usize>>>) -> AnyElement {
        ResultStrip::named("out", 1, move |ix, _, _| picked.borrow_mut().push(ix))
            .statements(4)
            .unseen(2)
            .item(ResultItem::new(1, "Open refunds").rows(500).more().agent("LedgerBot"))
            .item(ResultItem::new(3, "Statement 3").rows(1).edits().as_of("18:42"))
            .hidden(0, 6)
            .into_any_element()
    }

    /// The row is as high as every bar, with results and without.
    #[gpui_kit::test]
    fn the_row_is_a_bars_height(cx: &mut TestAppContext) {
        let window = harness::mount_sized(cx, 600., 100., |_, _| {
            gpui_kit::component::v_flex()
                .child(ResultStrip::named("none", 0, |_, _, _| {}))
                .child(ResultStrip::named("one", 1, |_, _, _| {}).item(ResultItem::new(1, "Rows").rows(500)))
                .into_any_element()
        });
        harness::look(cx, window, |window, _| {
            for id in ["none-value", "one-value"] {
                assert_eq!(window.find(id).bounds().size.height, crate::BAR_HEIGHT, "{id}");
            }
        });
    }

    /// Where the row can't hold the tabs and the commands, the commands go to
    /// a second line: the tabs keep a tab's width and nothing is cut.
    #[gpui_kit::test]
    fn a_narrow_row_keeps_a_tabs_width_and_every_command(cx: &mut TestAppContext) {
        let window = harness::mount_sized(cx, 320., 100., |_, _| {
            ResultStrip::named("out", 1, |_, _, _| {})
                .item(ResultItem::new(1, "Refunds by region and month").rows(500))
                .trailing(div().id("commands").test_support().w(gpui_kit::px(200.)).h(gpui_kit::px(20.)))
                .into_any_element()
        });
        harness::look(cx, window, |window, _| {
            let (tabs, commands) = (window.find("out-tabs").bounds(), window.find("commands").bounds());
            assert!(tabs.size.width >= gpui_kit::px(110.), "not a sliver: {tabs:?}");
            assert!(commands.right() <= gpui_kit::px(320.), "inside the row: {commands:?}");
            assert!(commands.top() >= tabs.bottom() || commands.left() >= tabs.right(), "neither over the other: {tabs:?} {commands:?}");
        });
    }

    #[test]
    fn a_tab_says_everything_it_knows_in_words() {
        let item = ResultItem::new(3, "Statement 3").rows(1).edits().as_of("18:42");
        assert_eq!(item.words(), "Statement 3, 1 row, kept from 18:42, uncommitted edits");
        assert_eq!(ResultItem::new(2, "Open…region").whole("Open refunds by region").words(), "Statement 2, Open refunds by region");
        assert_eq!(ResultItem::view("Plan").words(), "Plan");
    }

    #[gpui_kit::test]
    fn it_names_what_is_new_and_hidden_and_picks_by_number(cx: &mut TestAppContext) {
        let picked: Rc<RefCell<Vec<usize>>> = Default::default();
        let seen = picked.clone();
        let window = harness::mount_sized(cx, 760., 100., move |_, _| strip(seen.clone()));
        harness::look(cx, window, |window, _| {
            assert_eq!(window.find("out-value").label(), Some("Statement 1, Open refunds, more than 500 rows, run by LedgerBot selected"));
            window.find_by_label("Activity, 4 statements, 2 new");
            assert!(window.try_find("out-activity-count").is_some(), "the highlighted count");
            window.find_by_label("Statement 3, 1 row, kept from 18:42, uncommitted edits");
            assert!(window.try_find("out-after").is_some(), "six results are out of view");
            assert!(window.try_find("out-before").is_none());
        });
        harness::act(cx, window, |window, cx| {
            window.render_frame(cx);
            window.within("out-results").click(1usize, cx);
        });
        assert_eq!(*picked.borrow(), vec![2]);
    }

    /// A closable tab's button is named for its tab; the button, the keyboard
    /// and a middle click close without choosing, and another tab has none.
    #[gpui_kit::test]
    fn a_closable_tab_closes_without_being_chosen(cx: &mut TestAppContext) {
        use gpui_kit::MouseButton;
        use gpui_kit::test::ClickOptions;

        let said: Rc<RefCell<Vec<(&str, usize)>>> = Default::default();
        let seen = said.clone();
        let window = harness::mount_sized(cx, 760., 100., move |_, _| {
            let (chosen, closed) = (seen.clone(), seen.clone());
            ResultStrip::named("out", 1, move |ix, _, _| chosen.borrow_mut().push(("choose", ix)))
                .on_close(move |ix, _, _| closed.borrow_mut().push(("close", ix)))
                .item(ResultItem::new(1, "Open refunds").rows(3))
                .item(ResultItem::new(4, "Refund totals").rows(2).as_of("18:42").closable())
                .into_any_element()
        });
        harness::look(cx, window, |window, _| {
            window.find_by_label("Close Refund totals, from 18:42");
            assert!(window.try_find("out-close-0").is_none(), "the run's own tab has none");
        });
        harness::act(cx, window, |window, cx| {
            window.render_frame(cx);
            window.click("out-close-1", cx);
            window.render_frame(cx);
            window.click_with_options("out-tab-1", ClickOptions::new().with_button(MouseButton::Middle), cx);
        });
        assert_eq!(*said.borrow(), vec![("close", 2), ("close", 2)]);

        said.borrow_mut().clear();
        harness::act(cx, window, |window, cx| {
            // Round the tab order to the button, then Enter.
            for _ in 0..12 {
                window.render_frame(cx);
                if window.find("out-close-1").focused() == Some(true) {
                    break;
                }
                window.focus_next(cx);
            }
            window.render_frame(cx);
            window.press("enter", cx);
        });
        assert_eq!(*said.borrow(), vec![("close", 2)], "reached and pressed from the keyboard");
    }

    /// A tab's content stands as far from its left edge as from its right.
    #[gpui_kit::test]
    fn no_tab_leads_with_a_space(cx: &mut TestAppContext) {
        let window = harness::mount_sized(cx, 760., 100., move |_, _| strip(Rc::default()));
        harness::look(cx, window, |window, _| {
            let tab = window.find_by_label("Statement 3, 1 row, kept from 18:42, uncommitted edits").bounds();
            let content = window.find("out-tab-1").bounds();
            let (before, after) = (f32::from(content.left() - tab.left()), f32::from(tab.right() - content.right()));
            assert!((before - after).abs() < 1. && before < 14., "{before} before, {after} after");
        });
    }

    /// From Activity an arrow reaches the results, and Left from the first
    /// result comes back.
    #[gpui_kit::test]
    fn arrows_cross_between_activity_and_the_results(cx: &mut TestAppContext) {
        let picked: Rc<RefCell<Vec<usize>>> = Default::default();
        let seen = picked.clone();
        let window = harness::mount_sized(cx, 760., 100., move |_, _| strip(seen.clone()));
        harness::act(cx, window, |window, cx| {
            window.render_frame(cx);
            window.within("out-activity").click(0usize, cx);
        });
        harness::act(cx, window, |window, cx| {
            window.render_frame(cx);
            window.press("right", cx);
            window.render_frame(cx);
            window.press("enter", cx);
        });
        harness::act(cx, window, |window, cx| {
            window.render_frame(cx);
            window.press("left", cx);
            window.render_frame(cx);
            window.press("enter", cx);
        });
        assert_eq!(*picked.borrow(), vec![0, 1, 0]);
    }
}
