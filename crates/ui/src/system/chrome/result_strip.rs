//! ResultStrip: the proposed tab row of a tab's output (board `result-tabs`),
//! in its two forms: Activity pinned first, then one quiet segment per
//! result, each led by its statement's number, with the tabs out of view
//! counted at either end. `named` shows every result's name; `numbered`
//! shows numbers and names the chosen one alone.
//!
//! The screen shortens names (the tab row's one width policy), counts what
//! is out of view and passes only what the row draws.
//!
//! Not here: the row the app draws today (`ResultTabs`, until one form is
//! approved), the window's tab bar, and what a tab shows.

use std::rc::Rc;

use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::tab::{Tab, TabBar};
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::{ActiveTheme as _, Sizable as _, h_flex};
use gpui_kit::{
    AnyElement, App, InteractiveElement as _, IntoElement, ParentElement as _, RenderOnce, Role, SharedString, StatefulInteractiveElement as _, Styled as _, Window, div,
    prelude::FluentBuilder as _, rems,
};

use crate::system::{AgentMark, HiddenTabsChip, MarkKind, StateMark, StripSide, Tone, tabular_figures};
use crate::AppIcon;

type OnSelect = Rc<dyn Fn(usize, &mut Window, &mut App)>;

/// One result, as the row says it.
pub struct ResultItem {
    /// The statement's number in the file (the gutter's); `None` for a view
    /// without rows (the plan).
    number: Option<usize>,
    name: SharedString,
    rows: Option<usize>,
    more: bool,
    agent: Option<SharedString>,
    edits: bool,
    as_of: Option<SharedString>,
}

impl ResultItem {
    pub fn new(number: usize, name: impl Into<SharedString>) -> Self {
        Self { number: Some(number), name: name.into(), rows: None, more: false, agent: None, edits: false, as_of: None }
    }

    /// A tab that is not a statement's result (the plan).
    pub fn view(name: impl Into<SharedString>) -> Self {
        Self { number: None, ..Self::new(0, name) }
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
        if self.number.is_none_or(|n| self.name != format!("Statement {n}")) {
            add(&self.name);
        }
        if let Some(rows) = self.rows {
            add(&match (self.more, rows) {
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

/// Activity and the results, as the board proposes them.
#[derive(IntoElement)]
pub struct ResultStrip {
    id: SharedString,
    selected: usize,
    numbered: bool,
    statements: usize,
    running: bool,
    failed: bool,
    unseen: usize,
    items: Vec<ResultItem>,
    hidden: (usize, usize),
    trailing: Option<AnyElement>,
    on_select: OnSelect,
}

impl ResultStrip {
    /// Every result shows its name. `selected`: 0 is Activity, `n` the `n`th
    /// tab given; `on_select` is told the same numbering.
    pub fn named(id: impl Into<SharedString>, selected: usize, on_select: impl Fn(usize, &mut Window, &mut App) + 'static) -> Self {
        Self {
            id: id.into(),
            selected,
            numbered: false,
            statements: 0,
            running: false,
            failed: false,
            unseen: 0,
            items: Vec::new(),
            hidden: (0, 0),
            trailing: None,
            on_select: Rc::new(on_select),
        }
    }

    /// Results are their numbers; only the chosen one shows its name.
    pub fn numbered(id: impl Into<SharedString>, selected: usize, on_select: impl Fn(usize, &mut Window, &mut App) + 'static) -> Self {
        Self { numbered: true, ..Self::named(id, selected, on_select) }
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

    /// Results not in view before and after the ones drawn.
    pub fn hidden(mut self, before: usize, after: usize) -> Self {
        self.hidden = (before, after);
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

        let on_activity = self.on_select.clone();
        let new = (self.unseen > 0).then(|| div().text_xs().text_color(Tone::Warning.fg(cx)).child(format!("{} new", self.unseen)));
        let activity = TabBar::new(part("activity"))
            .segmented()
            .small()
            .when(self.selected == 0, |bar| bar.selected_index(0))
            .on_click(move |_, window, cx| on_activity(0, window, cx))
            .child(
                Tab::new().aria_label(activity_words).icon(AppIcon::Activity).suffix(
                    h_flex()
                        .gap_1p5()
                        .items_center()
                        .pr_2()
                        .child(div().text_sm().child("Activity"))
                        .children(new)
                        .children(state.map(|(kind, _)| StateMark::new(kind).tight())),
                ),
            );

        let selected = self.selected;
        let numbered = self.numbered;
        let on_result = self.on_select.clone();
        let count = self.items.len();
        let tabs = self.items.into_iter().enumerate().map(|(ix, item)| {
            let words = item.words();
            let tip = SharedString::from(words.clone());
            let chosen = selected == ix + 1;
            let full = !numbered || chosen || item.number.is_none();
            let number = item.number.map(|n| small(n.to_string()));
            let content = h_flex()
                .gap_1p5()
                .items_center()
                .px_2()
                .children(item.agent.clone().map(|agent| AgentMark::new(SharedString::from(format!("{id}-agent-{ix}")), agent).xsmall()))
                .children(number)
                .when(full, |row| row.child(div().max_w(rems(12.)).truncate().text_sm().child(item.name.clone())))
                .children(item.as_of.clone().map(|time| div().flex_none().text_xs().text_color(Tone::Warning.fg(cx)).child(format!("from {time}"))))
                .children(item.count().filter(|_| full).map(small))
                .children(item.edits.then(|| StateMark::new(MarkKind::Uncommitted).tight()));
            Tab::new().aria_label(words).suffix(content).tooltip(move |window, cx| Tooltip::new(tip.clone()).build(window, cx))
        });
        let results = TabBar::new(part("results"))
            .segmented()
            .small()
            .when(selected > 0 && selected <= count, |bar| bar.selected_index(selected - 1))
            .on_click(move |ix, window, cx| on_result(*ix + 1, window, cx))
            .children(tabs);

        let (before, after) = self.hidden;
        h_flex()
            .id(part("value"))
            .test_support()
            .role(Role::Label)
            .aria_label(said)
            .w_full()
            .gap_2()
            .px_2()
            .py_1()
            .items_center()
            .border_b_1()
            .border_color(theme.border)
            .child(div().flex_none().child(activity))
            .children((before > 0).then(|| HiddenTabsChip::new(part("before"), StripSide::Left, before)))
            .when(count > 0, |row| row.child(div().flex_initial().min_w_0().overflow_hidden().child(results)))
            .children((after > 0).then(|| HiddenTabsChip::new(part("after"), StripSide::Right, after)))
            .child(div().flex_1())
            .children(self.trailing.map(|trailing| div().flex_none().child(trailing)))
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
        ResultStrip::numbered("out", 1, move |ix, _, _| picked.borrow_mut().push(ix))
            .statements(4)
            .unseen(2)
            .item(ResultItem::new(1, "Open refunds").rows(500).more().agent("LedgerBot"))
            .item(ResultItem::new(3, "Statement 3").rows(1).edits().as_of("18:42"))
            .hidden(0, 6)
            .into_any_element()
    }

    #[test]
    fn a_tab_says_everything_it_knows_in_words() {
        let item = ResultItem::new(3, "Statement 3").rows(1).edits().as_of("18:42");
        assert_eq!(item.words(), "Statement 3, 1 row, kept from 18:42, uncommitted edits");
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
}
