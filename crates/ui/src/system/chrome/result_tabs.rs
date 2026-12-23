//! ResultTabs: the tab row of a tab's output (phase 29, board
//! `result-activity`): Activity pinned at the left, then one tab per result
//! set of the last run, then whatever the screen puts at the right end (the
//! receipt and its commands). The Activity tab carries the run's state (a
//! spinner while it runs, the failed mark after a failure), so it is seen
//! from a result tab too. The results scroll on their own; Activity never
//! leaves the row.
//!
//! Not here: what a tab shows (the screen's: `LogBlock`s, the grid), and the
//! window's tab bar of files and tables (`tab_line.rs`).

use std::rc::Rc;

use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::tab::{Tab, TabBar};
use gpui_kit::component::{ActiveTheme as _, h_flex};
use gpui_kit::{AnyElement, App, InteractiveElement as _, IntoElement, ParentElement as _, RenderOnce, Role, SharedString, StatefulInteractiveElement as _, Styled as _, Window, div, prelude::FluentBuilder as _, rems};

use crate::AppIcon;
use crate::system::{MarkKind, StateMark, tabular_figures};

type OnSelect = Rc<dyn Fn(usize, &mut Window, &mut App)>;

/// Activity and the last run's results, as tabs.
#[derive(IntoElement)]
pub struct ResultTabs {
    id: SharedString,
    selected: usize,
    statements: usize,
    running: bool,
    failed: bool,
    /// Name and rows (`None`: a view without rows, the plan).
    results: Vec<(SharedString, Option<usize>)>,
    trailing: Option<AnyElement>,
    on_select: OnSelect,
}

impl ResultTabs {
    /// `selected`: 0 is Activity, `n` the `n`th result. `on_select` is given
    /// the same numbering.
    pub fn new(id: impl Into<SharedString>, selected: usize, on_select: impl Fn(usize, &mut Window, &mut App) + 'static) -> Self {
        Self { id: id.into(), selected, statements: 0, running: false, failed: false, results: Vec::new(), trailing: None, on_select: Rc::new(on_select) }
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

    /// The last run failed.
    pub fn failed(mut self) -> Self {
        self.failed = true;
        self
    }

    /// A result set: its name and how many rows it has.
    pub fn result(mut self, name: impl Into<SharedString>, rows: usize) -> Self {
        self.results.push((name.into(), Some(rows)));
        self
    }

    /// A tab after the results that counts nothing (the plan).
    pub fn view(mut self, name: impl Into<SharedString>) -> Self {
        self.results.push((name.into(), None));
        self
    }

    /// What the screen puts at the row's right end.
    pub fn trailing(mut self, trailing: impl IntoElement) -> Self {
        self.trailing = Some(trailing.into_any_element());
        self
    }
}

impl RenderOnce for ResultTabs {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = cx.theme().clone();
        let id = self.id.clone();
        let count = |n: usize| div().text_xs().text_color(theme.muted_foreground).font_features(tabular_figures()).child(n.to_string());

        let state = if self.running { Some((MarkKind::Running, "running")) } else if self.failed { Some((MarkKind::Failed, "failed")) } else { None };
        let mut activity_name = String::from("Activity");
        if self.statements > 0 {
            activity_name.push_str(&format!(", {} statement{}", self.statements, if self.statements == 1 { "" } else { "s" }));
        }
        if let Some((_, word)) = state {
            activity_name.push_str(&format!(", {word}"));
        }
        let names: Vec<String> = std::iter::once(activity_name.clone())
            .chain(self.results.iter().map(|(name, rows)| match rows {
                Some(rows) => format!("{name}, {rows} row{}", if *rows == 1 { "" } else { "s" }),
                None => name.to_string(),
            }))
            .collect();
        let chosen = names.get(self.selected).cloned().unwrap_or_default();
        let said = format!("{chosen} selected, of {}", names.join("; "));

        let on_activity = self.on_select.clone();
        let activity = TabBar::new(SharedString::from(format!("{id}-activity")))
            .when(self.selected == 0, |bar| bar.selected_index(0))
            .on_click(move |_, window, cx| on_activity(0, window, cx))
            .child(
                Tab::new().aria_label(activity_name).icon(AppIcon::Activity).suffix(
                    h_flex()
                        .gap_1p5()
                        .items_center()
                        .pr_2()
                        .child(div().text_sm().child("Activity"))
                        .children((self.statements > 0).then(|| count(self.statements)))
                        .children(state.map(|(kind, _)| StateMark::new(kind).tight())),
                ),
            );

        let on_result = self.on_select.clone();
        let selected = self.selected;
        let results = TabBar::new(SharedString::from(format!("{id}-results")))
            .w_full()
            .when(selected > 0 && selected <= self.results.len(), |bar| bar.selected_index(selected - 1))
            .on_click(move |ix, window, cx| on_result(*ix + 1, window, cx))
            .children(self.results.iter().zip(names.iter().skip(1)).map(|((name, rows), said)| {
                Tab::new().aria_label(said.clone()).suffix(h_flex().gap_1p5().items_center().px_2().child(div().max_w(rems(14.)).truncate().text_sm().child(name.clone())).children(rows.map(&count)))
            }))
            .when_some(self.trailing, |bar, trailing| bar.suffix(trailing));

        h_flex()
            .id(SharedString::from(format!("{id}-value")))
            .test_support()
            .role(Role::Label)
            .aria_label(said)
            .w_full()
            .items_stretch()
            // Pinned: its own bar, a hairline between it and the results.
            .child(div().flex_none().border_r_1().border_color(theme.border).child(activity))
            .child(div().flex_1().min_w_0().child(results))
    }
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;

    use gpui_kit::test::{TestQueryExt as _, TestWindowExt as _};
    use gpui_kit::{AnyElement, TestAppContext};

    use super::*;
    use crate::system::harness;

    fn tabs(selected: usize, picked: Rc<RefCell<Vec<usize>>>) -> AnyElement {
        ResultTabs::new("out", selected, move |ix, _, _| picked.borrow_mut().push(ix))
            .statements(3)
            .running()
            .result("Open refunds", 3)
            .result("Refund totals", 1)
            .into_any_element()
    }

    /// Activity is first and says it is running; a click names the tab by the
    /// same numbering `selected` uses.
    #[gpui_kit::test]
    fn activity_is_pinned_first_and_each_tab_is_picked_by_number(cx: &mut TestAppContext) {
        let picked: Rc<RefCell<Vec<usize>>> = Default::default();
        let seen = picked.clone();
        let window = harness::mount_sized(cx, 760., 100., move |_, _| tabs(2, seen.clone()));
        harness::look(cx, window, |window, _| {
            assert_eq!(
                window.find("out-value").label(),
                Some("Refund totals, 1 row selected, of Activity, 3 statements, running; Open refunds, 3 rows; Refund totals, 1 row"),
            );
            let activity = window.find_by_label("Activity, 3 statements, running").bounds();
            assert!(activity.origin.x < window.find_by_label("Open refunds, 3 rows").bounds().origin.x);
        });
        // The kit's tabs are numbered within their bar.
        harness::act(cx, window, |window, cx| {
            window.render_frame(cx);
            window.within("out-activity").click(0usize, cx);
        });
        harness::act(cx, window, |window, cx| {
            window.render_frame(cx);
            window.within("out-results").click(0usize, cx);
        });
        assert_eq!(*picked.borrow(), vec![0, 1]);
    }
}
