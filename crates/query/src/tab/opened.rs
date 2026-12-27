//! The result tabs opened from Activity (board `activity-open`): what "Open"
//! on a block chooses or adds, closing them, which grid is on screen, and
//! the opened rows with their line. An opened tab is read only: kept rows,
//! sorted, searched, copied and exported here, never paged or edited. It
//! stays through later runs until the user closes it.
//!
//! Not here: the row of tabs ([`super::output_tabs`]), the kept rows
//! ([`super::log`]), copying and exporting themselves
//! ([`super::results_ui`]), the latest run's result ([`super::output_ui`]).

use gpui_kit::AnyElement;
use jnana_ui::system::{BottomLine, IconButton, ResultItem};

use super::log::KeptResult;
use super::output_tabs::named_item;
use super::*;
use crate::find::{FindBar, FindEvent};
use crate::table_query::reveal;

/// The opened tabs, oldest first.
///
/// Nothing bounds their number, and nothing needs to: each is a click of the
/// user's, holds no more rows than Activity keeps of a result (500; 100 in a
/// table tab), shares them with it rather than copying them, and goes when
/// closed.
#[derive(Default)]
pub(super) struct OpenedTabs {
    tabs: Vec<Opened>,
    /// The one chosen; it is on screen unless Activity or the plan is.
    front: Option<usize>,
}

impl OpenedTabs {
    /// Back to the latest run's results.
    pub(super) fn leave(&mut self) {
        self.front = None;
    }
}

pub(super) struct Opened {
    /// The statement's entry in the log.
    seq: u64,
    pub(super) rows: KeptResult,
    /// When the rows are from ("18:42").
    from: SharedString,
    pub(super) grid: Entity<TableState<ResultsGrid>>,
    find: Entity<FindBar>,
    _subscriptions: [Subscription; 2],
}

impl QueryTab {
    /// A run starts, asked for by an agent or not. Which tab comes forward
    /// stays the rule of a run started with a result tab in front: yours
    /// moves on from an opened tab too; an agent's, and the next part of a
    /// file run, leave you on it. Call it before the outputs are cleared.
    pub(super) fn leave_opened_for_run(&mut self, by_agent: bool) {
        if !by_agent && self.run_by.is_none() && !self.append_outputs {
            self.opened.leave();
        }
    }

    /// The opened tab on screen, when one is.
    pub(super) fn opened_front(&self) -> Option<&Opened> {
        if self.activity_front || self.output_kind != OutputKind::Results {
            return None;
        }
        self.opened.front.and_then(|at| self.opened.tabs.get(at))
    }

    /// The grid on screen: an opened tab's, else the latest run's.
    pub(super) fn front_table(&self) -> Option<Entity<TableState<ResultsGrid>>> {
        self.opened_front().map(|o| o.grid.clone()).or_else(|| self.selected_table())
    }

    /// The grid on screen and the statement its rows came from.
    pub(super) fn front_source(&self) -> Option<(Entity<TableState<ResultsGrid>>, String, Engine)> {
        if let Some(o) = self.opened_front() {
            return Some((o.grid.clone(), o.rows.source.sql.clone(), o.rows.source.engine));
        }
        let table = self.selected_table()?;
        let output = self.outputs.get(self.selected_output)?;
        Some((table, output.sql.clone(), output.engine))
    }

    /// The grid on screen (read by the automation driver, which acts on what
    /// the user sees; an agent reads [`Self::shown_results`], the latest).
    pub fn front_results(&self) -> Option<Entity<TableState<ResultsGrid>>> {
        self.front_table()
    }

    /// The opened tabs as the automation driver reads them: name, the time
    /// the rows are from, rows kept, rows the result had, and whether it is
    /// on screen.
    pub fn opened_summary(&self) -> Vec<(String, String, usize, usize, bool)> {
        let front = self.opened_front().map(|o| o.seq);
        self.opened.tabs.iter().map(|o| (o.name().to_string(), o.from.to_string(), o.rows.kept(), o.rows.total, front == Some(o.seq))).collect()
    }

    /// How many tabs the latest run has: its results and the plan.
    pub(super) fn latest_tab_count(&self) -> usize {
        self.result_outputs().len() + usize::from(self.plan.is_some())
    }

    /// Where the opened tab on screen stands among the opened ones.
    pub(super) fn opened_at(&self) -> Option<usize> {
        self.opened_front().and(self.opened.front)
    }

    /// The opened tabs as the row says them.
    pub(super) fn opened_items(&self) -> Vec<ResultItem> {
        self.opened
            .tabs
            .iter()
            .map(|o| {
                let source = &o.rows.source;
                let mut item = named_item(source.number, o.name()).rows(o.rows.kept()).as_of(o.from.clone()).closable();
                if o.rows.total > o.rows.kept() {
                    item = item.more();
                }
                if let Some(agent) = &source.agent {
                    item = item.agent(agent.clone());
                }
                item
            })
            .collect()
    }

    /// The latest run's tab (as the row numbers them) still holding `rows`.
    fn latest_tab_of(&self, rows: &KeptResult, cx: &App) -> Option<usize> {
        self.result_outputs()
            .iter()
            .position(|(_, set, output)| {
                *set == 0 && output.table(0).is_some_and(|t| Some(t.entity_id()) == rows.source.grid && t.read(cx).delegate().holds(&rows.cells))
            })
            .map(|at| at + 1)
    }

    /// "Open" on the result of statement `seq`: the latest run's tab that
    /// holds it, else the tab already opened on it, else a new one. The
    /// keyboard goes to the rows.
    pub(super) fn open_result(&mut self, seq: u64, window: &mut Window, cx: &mut Context<Self>) {
        let Some(rows) = self.log.results.get(&seq).filter(|r| !r.columns.is_empty() && r.total > 0).cloned() else { return };
        let n = match self.latest_tab_of(&rows, cx) {
            Some(n) => n,
            None => {
                let at = match self.opened.tabs.iter().position(|o| o.seq == seq) {
                    Some(at) => at,
                    None => {
                        let tab = self.new_opened(seq, rows, window, cx);
                        self.opened.tabs.push(tab);
                        self.opened.tabs.len() - 1
                    }
                };
                self.latest_tab_count() + at + 1
            }
        };
        self.select_result_tab(n, window, cx);
        if let Some(table) = self.front_table() {
            table.focus_handle(cx).focus(window, cx);
        }
    }

    /// Shows the opened tab `at`.
    pub(super) fn show_opened(&mut self, at: usize, cx: &mut Context<Self>) {
        if at >= self.opened.tabs.len() {
            return;
        }
        self.opened.front = Some(at);
        self.activity_front = false;
        self.output_kind = OutputKind::Results;
        if self.panel == PanelSize::Collapsed {
            self.panel = PanelSize::Normal;
        }
        self.context_menu = None;
        cx.notify();
    }

    /// Closes the tab numbered `n` in the row. Closing the one on screen
    /// chooses its neighbour, else Activity.
    pub(super) fn close_result_tab(&mut self, n: usize, window: &mut Window, cx: &mut Context<Self>) {
        let latest = self.latest_tab_count();
        let Some(at) = n.checked_sub(latest + 1).filter(|at| *at < self.opened.tabs.len()) else { return };
        let chosen = self.opened_at() == Some(at);
        self.opened.tabs.remove(at);
        self.opened.front = match self.opened.front {
            Some(front) if front == at => None,
            Some(front) if front > at => Some(front - 1),
            front => front,
        };
        self.context_menu = None;
        if chosen {
            let next = n.min(latest + self.opened.tabs.len());
            self.select_result_tab(next, window, cx);
            if let Some(table) = self.front_table().filter(|_| next > 0) {
                table.focus_handle(cx).focus(window, cx);
            }
        } else {
            // The close button that may have had the keyboard is gone.
            gpui_kit::Focusable::focus_handle(&*self, cx).focus(window, cx);
        }
        cx.notify();
    }

    fn new_opened(&mut self, seq: u64, rows: KeptResult, window: &mut Window, cx: &mut Context<Self>) -> Opened {
        let from = self.log.entries.iter().find(|e| e.seq == seq).map(|e| e.at.format("%H:%M").to_string()).unwrap_or_default();
        let mut grid = ResultsGrid::of_kept(rows.columns.clone(), rows.cells.clone(), window, cx);
        let key = pins::pin_key(self.connection(cx), &rows.source.sql, rows.source.engine, grid.column_names());
        grid.restore_pins(key, cx);
        let table = cx.new(|cx| {
            TableState::new(grid, window, cx).cell_selectable(true).row_selectable(true).row_header(false).col_movable(false).col_selectable(false).sortable(true)
        });
        let watch = cx.subscribe_in(&table, window, |this, table, event: &TableEvent, window, cx| match event {
            TableEvent::RightClickedCell(_, _) => this.open_cell_menu(table.clone(), window, cx),
            TableEvent::ClearSelection => {
                table.update(cx, |t, cx| {
                    t.delegate_mut().clear_picked();
                    cx.notify();
                });
                cx.notify();
            }
            _ => cx.notify(),
        });
        let find = cx.new(|cx| FindBar::new(window, cx));
        let searched = table.clone();
        let finding = cx.subscribe_in(&find, window, move |_, find, event: &FindEvent, window, cx| {
            match event {
                FindEvent::Changed(query) => {
                    let at = searched.update(cx, |t, cx| {
                        t.delegate_mut().set_find(Some(query));
                        cx.notify();
                        t.delegate().find_current()
                    });
                    if let Some(at) = at {
                        reveal(&searched, at, cx);
                    }
                }
                FindEvent::Next | FindEvent::Previous => {
                    let forward = *event == FindEvent::Next;
                    if let Some(at) = searched.update(cx, |t, _| t.delegate_mut().find_step(forward)) {
                        reveal(&searched, at, cx);
                    }
                }
                FindEvent::Closed => {
                    searched.update(cx, |t, cx| {
                        t.delegate_mut().set_find(None);
                        cx.notify();
                    });
                    searched.focus_handle(cx).focus(window, cx);
                }
            }
            let label = searched.read(cx).delegate().find_matches().and_then(|m| m.label());
            find.update(cx, |f, cx| f.set_label(label, cx));
            cx.notify();
        });
        Opened { seq, rows, from: from.into(), grid: table, find, _subscriptions: [watch, finding] }
    }

    /// ⌘F over an opened tab: its own find field.
    pub(super) fn open_opened_find(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(find) = self.opened_front().map(|o| o.find.clone()) else { return false };
        find.update(cx, |f, cx| f.open(window, cx));
        true
    }

    /// The find field of the opened tab on screen (a table tab's path row).
    pub(super) fn opened_find(&self) -> Option<Entity<FindBar>> {
        self.opened_front().map(|o| o.find.clone())
    }

    /// Whether "Run again" is offered: only for a result kept in part, only
    /// for one that reads, and in a table tab only while its query is still
    /// that one.
    fn may_run_again(&self, opened: &Opened) -> bool {
        let source = &opened.rows.source;
        // The log holds the statement as split off: without the table
        // query's own end.
        let bare = |sql: &str| sql.trim().trim_end_matches(';').trim_end().to_string();
        opened.rows.total > opened.rows.kept()
            && self.running.is_none()
            && source.engine.dialect().statement_kind(&source.sql) == crate::StatementKind::Read
            && self.table.as_ref().is_none_or(|t| bare(&t.sql) == bare(&source.sql))
    }

    /// Run again, under the opened rows: the statement as it was sent, as
    /// your own run; its result arrives as the latest run's tabs.
    pub(super) fn run_opened_again(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(sql) = self.opened_front().filter(|o| self.may_run_again(o)).map(|o| o.rows.source.sql.clone()) else { return };
        if self.is_table_tab() {
            self.start(RunKind::Table, window, cx);
            return;
        }
        if self.awaiting_reconnect.is_some() || self.waiting.is_some() || self.confirming.is_some() || self.is_paging(cx) {
            return;
        }
        if !self.connection(cx).is_some_and(|id| ConnectionRegistry::global(cx).read(cx).connection(id).is_some()) {
            self.show_problem("Not connected", Some("Connect, then run again.".into()), cx);
            return;
        }
        // Open grid edits are asked about first, as for any run of yours.
        let tab = cx.entity().downgrade();
        let again = move |window: &mut Window, cx: &mut App| {
            _ = tab.update(cx, |tab, cx| tab.run_opened_again(window, cx));
        };
        if !self.results_ui.update(cx, |c, cx| c.allow_user_run(again, window, cx)) {
            return;
        }
        // Nothing of an earlier run goes with it, least of all an agent's
        // name or card.
        self.confirm_stop = None;
        self.append_outputs = false;
        self.confirm_answer = None;
        self.held_commit = None;
        self.sqlplus_stop = None;
        self.left = None;
        self.commit_allowed_for = None;
        self.card = None;
        self.next_run_reason = None;
        self.preconfirmed = None;
        self.run_by = None;
        self.notice = None;
        self.run_base = None;
        self.last_run_names.clear();
        self.ran_range.clear(cx);
        self.launch_again(sql, RunKind::Statement, window, cx);
    }

    /// The opened rows, or their text (Raw), over the line that says how
    /// many are here and when they are from. `None` when none is on screen.
    pub(super) fn render_opened(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let opened = self.opened_front()?;
        let (grid, find, from) = (opened.grid.clone(), opened.find.clone(), opened.from.clone());
        let (kept, total) = (opened.rows.kept(), opened.rows.total);
        let run_again = self.may_run_again(opened);
        let raw = if self.raw { self.render_raw(window, cx) } else { None };
        let is_raw = raw.is_some();
        let body = match raw {
            Some(raw) => raw,
            None => {
                let at = self.right_click_at.clone();
                let search = find.clone();
                div()
                    .id("opened-grid")
                    .test_support()
                    .key_context(RESULTS_CONTEXT)
                    .on_action(cx.listener(Self::copy_cell))
                    .on_action(cx.listener(|this, _: &gpui_kit::component::input::Copy, window, cx| this.copy_cell(&CopyCell, window, cx)))
                    .on_action(cx.listener(Self::copy_row))
                    .on_action(cx.listener(Self::toggle_pin_column))
                    .on_action(move |_: &jnana_ui::actions::FindInResults, window, cx| search.update(cx, |f, cx| f.open(window, cx)))
                    .size_full()
                    .capture_any_mouse_down(move |e, _, _| at.set(e.position))
                    .child(crate::grid_view::CachedGrid::tab(&grid))
                    .into_any_element()
            }
        };
        let count = if total > kept {
            format!("{} of {} rows kept", fmt::count(kept as u64), fmt::count(total as u64))
        } else {
            format!("{} row{}", fmt::count(total as u64), if total == 1 { "" } else { "s" })
        };
        let again = run_again.then(|| {
            IconButton::labelled("run-opened-again", AppIcon::Run, "Run again").on_click(cx.listener(|this, _, window, cx| this.run_opened_again(window, cx)))
        });
        // A table tab's Raw, Copy and Export stand on its result's tabs; its
        // line has find and what was copied.
        let end = if self.is_table_tab() {
            let find = (!is_raw).then_some(find);
            h_flex().gap_1().items_center().children(find).children(self.copied_words(cx)).children(again).into_any_element()
        } else {
            let status = self.render_status(window, cx);
            let end = h_flex().gap_1().items_center().when(!is_raw, |row| row.child(find));
            match status {
                Some(status) => end.child(status).into_any_element(),
                None => {
                    let selected = selected_rows(grid.read(cx), false).len();
                    end.children(again)
                        .child(
                            IconButton::labelled("raw-results", AppIcon::RawText, "Raw")
                                .pressed(self.raw)
                                .tooltip(if self.raw { "Show the grid" } else { "Show raw results" })
                                .shortcut(Box::new(ToggleRawResults), Some(QUERY_CONTEXT))
                                .on_click(cx.listener(|this, _, window, cx| this.toggle_raw(window, cx))),
                        )
                        .child(self.render_copy_button(kept, selected, cx))
                        .when(!self.is_narrow(cx), |row| row.child(self.render_export_button(cx)))
                        .into_any_element()
                }
            }
        };
        let line = BottomLine::new().count(Some(count.into())).hint(Some(format!("from {from}").into())).end(Some(end));
        Some(v_flex().size_full().child(div().flex_1().min_h_0().child(body)).child(line).into_any_element())
    }
}

impl Opened {
    /// Its tab's name: the query's when it ran, else its statement's number.
    fn name(&self) -> SharedString {
        self.rows.source.name.clone().unwrap_or_else(|| format!("Statement {}", self.rows.source.number).into())
    }
}
