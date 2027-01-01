//! Which output is in front (phase 29): Activity, one of the last run's
//! results, the plan, or a tab opened from Activity; and the row of tabs
//! that says and picks it, with what that row remembers (its scroll, what is
//! out of view, what of Activity has been looked at).
//!
//! Not here: what each shows (`log_ui`, `output_ui`, `opened`), opening and
//! closing a tab ([`super::opened`]), the run that decides which comes
//! forward ([`super::run`]), how the row looks
//! (`jnana_ui::system::ResultStrip`).

use std::cell::Cell;
use std::rc::Rc;

use gpui_kit::base::ElementExt as _;
use gpui_kit::component::h_flex;
use gpui_kit::{AnyElement, Context, Focusable as _, ParentElement as _, Pixels, ScrollHandle, SharedString, Styled as _, Window, div, point, px};
use jnana_ui::system::{ResultItem, ResultStrip, hidden_tabs};

use super::{OutputBody, OutputKind, PanelSize, QueryTab, StatementOutput};

/// Characters a result tab's name keeps before it is cut in the middle.
const NAME_CHARS: usize = 26;

/// What the row of output tabs keeps between frames.
#[derive(Default)]
pub(super) struct TabRow {
    /// Where the results' tabs are scrolled to.
    scroll: ScrollHandle,
    /// How many tabs out of view the row was last drawn with.
    hidden: Rc<Cell<(usize, usize)>>,
    /// The tab last brought into view, of how many, and where the row's end
    /// was then: a pane made narrower moves it.
    revealed: Option<(usize, usize, Pixels)>,
    /// Where what follows the tabs was last drawn.
    end: Rc<Cell<Pixels>>,
    /// Still bringing it into view: a count that appears beside the row
    /// narrows it and would cut the tab, so it is scrolled to again until a
    /// frame keeps the counts it was drawn with.
    revealing: Rc<Cell<bool>>,
    /// The row's own width, as last drawn: what of the result's commands fits
    /// on it ([`super::output_ui`]).
    pub(super) width: Rc<Cell<Option<Pixels>>>,
    /// How many of Activity's blocks have been looked at.
    seen: usize,
    /// A run of the user's own just ended: they watched it.
    watched: bool,
}

impl TabRow {
    pub(super) fn seen_your_run(&mut self) {
        self.watched = true;
    }
}

/// A long name cut in its middle, so names that differ at either end stay
/// apart.
fn short(name: &str) -> Option<String> {
    let chars: Vec<char> = name.chars().collect();
    (chars.len() > NAME_CHARS).then(|| {
        let head: String = chars[..16].iter().collect();
        let tail: String = chars[chars.len() - 8..].iter().collect();
        format!("{}…{}", head.trim_end(), tail.trim_start())
    })
}

/// A result's tab, its long name cut and kept whole for the tooltip.
pub(super) fn named_item(number: usize, name: SharedString) -> ResultItem {
    match short(&name) {
        Some(cut) => ResultItem::new(number, cut).whole(name),
        None => ResultItem::new(number, name),
    }
}

impl QueryTab {
    /// Activity is in front of the results.
    pub fn activity_front(&self) -> bool {
        self.activity_front
    }

    /// Brings Activity forward, unfolding a hidden panel; the keyboard stays.
    pub(super) fn front_activity(&mut self, cx: &mut Context<Self>) {
        if !self.activity_front || self.panel == PanelSize::Collapsed {
            self.log.switched = Some(std::time::Instant::now());
        }
        if !self.activity_front {
            self.activity_took_rows = false;
        }
        self.activity_front = true;
        self.output_kind = OutputKind::Results;
        if self.panel == PanelSize::Collapsed {
            self.panel = PanelSize::Normal;
        }
        cx.notify();
    }

    /// Your run of `total` statements begins. With several, Activity comes
    /// forward, the one place that shows them all; where you go from there
    /// while they run is yours. A table tab never moves.
    pub(super) fn front_for_run(&mut self, total: usize, cx: &mut Context<Self>) {
        // A file run that stops at a question, or goes on after one, sends
        // its statements in parts.
        let several = total > 1 || self.stmt_offset > 0 || self.confirm_stop.is_some();
        if several && self.run_by.is_none() && !self.is_table_tab() {
            self.front_activity(cx);
        }
    }

    /// Activity forward, with the keyboard in it.
    pub fn show_activity(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // A table tab's rows with the keyboard have it again after ⌘J back.
        let from_rows = if self.activity_front {
            self.activity_took_rows
        } else {
            self.table.is_some()
                && self.selected_table().is_some_and(|t| {
                    t.read(cx).focus_handle(cx).is_focused(window) || (self.focus_handle.is_focused(window) && t.read(cx).delegate().awaits_keys())
                })
        };
        self.front_activity(cx);
        self.activity_took_rows = from_rows;
        self.log.focus.focus(window, cx);
    }

    /// ⌘J: to Activity, and again back to the result.
    pub fn toggle_activity(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.activity_front || self.panel == PanelSize::Collapsed {
            self.show_activity(window, cx);
            return;
        }
        self.activity_front = false;
        self.log.find = None;
        let focus = gpui_kit::Focusable::focus_handle(&*self, cx);
        focus.focus(window, cx);
        // The grid takes it from the tab once it is drawn again.
        if std::mem::take(&mut self.activity_took_rows)
            && let Some(table) = self.selected_table()
        {
            table.update(cx, |t, cx| {
                t.delegate_mut().take_keys_when_drawn(focus);
                cx.notify();
            });
        }
        cx.notify();
    }

    /// The results that have a tab, in order: each result set of the outputs
    /// with rows, as (output, set, the output). After a failed run, the
    /// earlier rows the tab kept.
    pub(super) fn result_outputs(&self) -> Vec<(Option<usize>, usize, &StatementOutput)> {
        if self.stale
            && let Some(kept) = &self.kept
        {
            return (0..=kept.more.len()).map(|set| (None, set, kept)).collect();
        }
        self.outputs
            .iter()
            .enumerate()
            .filter(|(_, o)| matches!(o.body, OutputBody::Rows(_)))
            .flat_map(|(ix, o)| (0..=o.more.len()).map(move |set| (Some(ix), set, o)))
            .collect()
    }

    /// The tab in front, as `ResultStrip` numbers them (0 is Activity; past
    /// the last: none of them).
    fn selected_result_tab(&self) -> usize {
        if self.activity_front {
            return 0;
        }
        if let Some(at) = self.opened_at() {
            return self.latest_tab_count() + at + 1;
        }
        let results = self.result_outputs();
        if self.output_kind == OutputKind::Plan {
            return results.len() + 1;
        }
        results
            .iter()
            .position(|(ix, set, _)| *set == self.selected_set && ix.is_none_or(|ix| ix == self.selected_output))
            .map_or(usize::MAX, |at| at + 1)
    }

    /// Chooses tab `n` of the row: Activity, the `n`th result, after them
    /// the plan, then the tabs opened from Activity.
    pub fn select_result_tab(&mut self, n: usize, window: &mut Window, cx: &mut Context<Self>) {
        if n == 0 {
            self.show_activity(window, cx);
            return;
        }
        let latest = self.latest_tab_count();
        if n > latest {
            self.log.find = None;
            self.show_opened(n - latest - 1, cx);
            return;
        }
        self.opened.leave();
        let results = self.result_outputs();
        let count = results.len();
        let picked = results.get(n - 1).map(|(ix, set, _)| (*ix, *set));
        self.activity_front = false;
        self.log.find = None;
        match picked {
            Some((ix, set)) => {
                // Kept rows (`None`) belong to no output of this run.
                self.select_result(ix.unwrap_or(self.selected_output), set, window, cx);
                self.set_output_kind(OutputKind::Results, cx);
            }
            None if n == count + 1 && self.plan.is_some() => self.set_output_kind(OutputKind::Plan, cx),
            None => cx.notify(),
        }
    }

    /// A count at an end of the row: one page of results that way.
    fn page_result_tabs(&mut self, toward_end: bool, cx: &mut Context<Self>) {
        self.tab_row.revealing.set(false);
        let scroll = &self.tab_row.scroll;
        let (page, at, max) = (scroll.bounds().size.width, scroll.offset(), scroll.max_offset().x);
        let x = if toward_end { (at.x - page).max(-max) } else { (at.x + page).min(px(0.)) };
        scroll.set_offset(point(x, at.y));
        cx.notify();
    }

    /// The name of the query `output`'s rows came from: as the file names it
    /// now while that place still holds the query that ran (a rename shows),
    /// else as it was named when it ran.
    fn name_of_rows(&self, output: &StatementOutput, cx: &Context<Self>) -> Option<String> {
        let bare = |sql: &str| sql.trim().trim_end_matches(';').trim_end().to_string();
        let there = output.statement.and_then(|n| Some((self.statements.get(n)?, self.statement_sql(n, cx)?)));
        match there {
            Some((statement, sql)) if bare(&sql) == bare(&output.sql) => statement.name().map(str::to_string),
            _ => output.name.clone(),
        }
    }

    /// One result's tab. `at`: its place among the run's outputs; `set`:
    /// which of the statement's result sets.
    fn result_item(&self, at: usize, set: usize, output: &StatementOutput, cx: &Context<Self>) -> Option<ResultItem> {
        let table = output.table(set)?;
        let number = output.statement.unwrap_or(at) + 1;
        let name: SharedString = match &self.table {
            Some(_) => "Rows".into(),
            None => match self.name_of_rows(output, cx) {
                Some(name) => name.into(),
                None => format!("Statement {number}").into(),
            },
        };
        // A statement's further results are told apart from its first.
        let name: SharedString = if set == 0 { name } else { format!("{name} · result {}", set + 1).into() };
        let grid = table.read(cx).delegate();
        let mut item = named_item(number, name).rows(grid.fetched_rows());
        if grid.truncated() {
            item = item.more();
        }
        if grid.has_marks() {
            item = item.edits();
        }
        if let Some(agent) = &output.agent {
            item = item.agent(agent.clone());
        }
        if self.stale
            && let Some(at) = &self.rows_at
        {
            item = item.as_of(at.clone());
        }
        Some(item)
    }

    /// The row of tabs, with `trailing` at its right end.
    pub(super) fn result_tabs(&mut self, trailing: Option<AnyElement>, cx: &mut Context<Self>) -> ResultStrip {
        let (statements, bad) = self.log_count(self.tab_row.seen, cx);
        // Looked at: Activity is in front, or the user is watching their run.
        let looking = self.activity_front && self.panel != PanelSize::Collapsed;
        let own_run = self.running.is_some() && self.run_by.is_none();
        if std::mem::take(&mut self.tab_row.watched) || looking || own_run {
            self.tab_row.seen = statements;
        }
        self.tab_row.seen = self.tab_row.seen.min(statements);
        let unseen = statements - self.tab_row.seen;

        let selected = self.selected_result_tab();
        let results: Vec<ResultItem> =
            self.result_outputs().into_iter().filter_map(|(ix, set, output)| self.result_item(ix.unwrap_or(0), set, output, cx)).collect();
        let opened = self.opened_items();
        let count = results.len() + usize::from(self.plan.is_some()) + opened.len();
        // A tab newly chosen, a new set of them, or less room: bring it into
        // view.
        let end = self.tab_row.end.get();
        if self.tab_row.revealed != Some((selected, count, end)) {
            self.tab_row.revealed = Some((selected, count, end));
            self.tab_row.revealing.set(true);
        }
        if self.tab_row.revealing.get() && (1..=count).contains(&selected) {
            self.tab_row.scroll.scroll_to_item(selected - 1);
        }
        let (before, after) = hidden_tabs(&self.tab_row.scroll, count);
        self.tab_row.hidden.set((before, after));
        // After the tabs' own layout this frame: when the counts differ from
        // the ones drawn, draw the row again.
        let (drawn, scroll, view) = (self.tab_row.hidden.clone(), self.tab_row.scroll.clone(), cx.entity_id());
        let revealing = self.tab_row.revealing.clone();
        let end_at = self.tab_row.end.clone();
        let watch = div().absolute().size_0().on_prepaint(move |bounds, window, _| {
            if end_at.replace(bounds.origin.x) != bounds.origin.x {
                window.on_next_frame(move |_, cx| cx.notify(view));
            }
            if hidden_tabs(&scroll, count) != drawn.get() {
                window.on_next_frame(move |_, cx| cx.notify(view));
            } else {
                revealing.set(false);
            }
        });

        let me = cx.entity().downgrade();
        let pager = me.clone();
        let closer = me.clone();
        let mut tabs = ResultStrip::named("output-kind", selected, move |n, window, cx| {
            _ = me.update(cx, |this, cx| this.select_result_tab(n, window, cx));
        })
        .statements(statements)
        .on_close(move |n, window, cx| {
            _ = closer.update(cx, |this, cx| this.close_result_tab(n, window, cx));
        })
        .unseen(unseen)
        .scroll(&self.tab_row.scroll)
        .hidden(before, after)
        .on_page(move |toward_end, _, cx| {
            _ = pager.update(cx, |this, cx| this.page_result_tabs(toward_end, cx));
        })
        .trailing(h_flex().child(watch).children(trailing));
        if self.running.is_some() {
            tabs = tabs.running();
        } else if (bad && unseen > 0) || self.outputs.iter().any(|o| o.error.is_some()) {
            tabs = tabs.failed();
        }
        for item in results {
            tabs = tabs.item(item);
        }
        if self.plan.is_some() {
            tabs = tabs.item(ResultItem::view("Plan"));
        }
        for item in opened {
            tabs = tabs.item(item);
        }
        tabs
    }
}
