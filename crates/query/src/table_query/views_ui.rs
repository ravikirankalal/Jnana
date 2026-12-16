//! Recent views in the table query bar (phase 22, Q22-5, TT7 and TT8): the
//! Views button at the bar's start opens the table's last views, newest
//! first; one shows again with a click, ⌥⌘[ and ⌥⌘] step back and forward.
//! A view whose rows differ from the grid's runs the table query again
//! (asking first when there are unsaved edits, as every change of the bar
//! does); one that differs only in its columns changes them in place.
//!
//! What is recorded: a finished load of a new filter, sort or group goes to
//! the top; pinning or hiding changes the top entry in place (see
//! [`crate::views`]).

use gpui_kit::component::popover::Popover;
use gpui_kit::component::{ActiveTheme as _, v_flex};
use gpui_kit::{
    AnyElement, Anchor, App, Context, Entity, InteractiveElement as _, IntoElement, ParentElement as _, StatefulInteractiveElement as _,
    Styled as _, Window, prelude::FluentBuilder as _, rems,
};
use gpui_kit::component::table::TableState;
use jnana_ui::{AppIcon, IconButton, NO_OTHER_VIEWS, ViewRow, ViewsFooter, ViewsHeading};

use super::ResultsControls;
use crate::grid::ResultsGrid;
use crate::views::{self, TableView};

/// The grid's columns as a view keeps them: pinned (in pin order) and
/// hidden, by name.
fn grid_columns(grid: &ResultsGrid) -> (Vec<String>, Vec<String>) {
    let name = |c: &usize| grid.columns().get(*c).map(|col| col.name.clone());
    let pinned = grid.pinned_columns().iter().filter_map(name).collect();
    let hidden = grid.hidden_columns().iter().filter_map(name).collect();
    (pinned, hidden)
}

/// Pins and hides the grid's columns as `view` says (names it lacks are
/// skipped).
fn apply_columns(table: &mut TableState<ResultsGrid>, view: &TableView, cx: &mut Context<TableState<ResultsGrid>>) {
    let index = |grid: &ResultsGrid, name: &str| grid.column_index(name);
    ResultsGrid::relayout(table, cx, |grid| {
        grid.unpin_all();
        for name in &view.pinned {
            if let Some(c) = index(grid, name) {
                grid.toggle_pin(c);
            }
        }
        grid.show_all_columns();
        for name in &view.hidden {
            if let Some(c) = index(grid, name) {
                grid.hide_column(c);
            }
        }
    });
}

impl ResultsControls {
    /// Where this table's views are kept: its connection and schema.table.
    pub(super) fn views_key(&self) -> Option<String> {
        let table = self.table.as_ref()?;
        let connection = self.connection?;
        Some(views::table_key(connection, &table.target.schema, &table.target.name))
    }

    /// What the grid on show is, as a view.
    fn current_view(&self, cx: &App) -> Option<TableView> {
        let grid = self.grid()?;
        let (pinned, hidden) = grid_columns(grid.read(cx).delegate());
        Some(TableView::new(&self.applied, self.applied.group.clone(), pinned, hidden, Vec::new()))
    }

    /// A table query's grid arrived (`attach`): the columns a shown view
    /// asked for go on, then the view is recorded unless it is the one the
    /// list already points at.
    pub(super) fn on_view_loaded(&mut self, grid: &Entity<TableState<ResultsGrid>>, cx: &mut Context<Self>) {
        let Some(key) = self.views_key() else { return };
        if let Some(wanted) = self.pending_view.take() {
            let rows = TableView::new(&self.applied, self.applied.group.clone(), Vec::new(), Vec::new(), Vec::new());
            if wanted.same_rows(&rows) {
                grid.update(cx, |t, cx| apply_columns(t, &wanted, cx));
            }
        }
        self.record_view(&key, cx);
    }

    /// The grid's columns changed (pin, hide): the view on show follows.
    pub(super) fn on_view_columns(&mut self, cx: &mut Context<Self>) {
        if self.pending_view.is_some() {
            return;
        }
        let Some(key) = self.views_key() else { return };
        self.record_view(&key, cx);
    }

    fn record_view(&mut self, key: &str, cx: &mut Context<Self>) {
        let Some(current) = self.current_view(cx) else { return };
        let list = views::listed(key, cx);
        if list.get(self.view_at).is_some_and(|v| v.same(&current)) {
            return;
        }
        // Columns only, on the newest view: it changes in place.
        let at_top = self.view_at == 0;
        if at_top && list.first().is_some_and(|top| top.same_rows(&current)) {
            views::change(cx, |v| {
                v.update_top(key, |top| {
                    top.pinned = current.pinned.clone();
                    top.hidden = current.hidden.clone();
                })
            });
        } else {
            views::change(cx, |v| v.record(key, current));
        }
        self.view_at = 0;
        cx.notify();
    }

    /// Shows listed view `ix` (a click in the list): it moves to the top.
    pub fn show_view(&mut self, ix: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(key) = self.views_key() else { return };
        let Some(view) = views::listed(&key, cx).get(ix).cloned() else { return };
        self.views_open = false;
        views::change(cx, |v| v.show(&key, ix).is_some());
        self.view_at = 0;
        self.apply_view(view, window, cx);
    }

    /// ⌥⌘[ (`back`, older) and ⌥⌘]: the next view in the list, without
    /// reordering it. Nothing past either end.
    pub fn step_view(&mut self, back: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(key) = self.views_key() else { return };
        let list = views::listed(&key, cx);
        let Some(at) = (match back {
            true => (self.view_at + 1 < list.len()).then_some(self.view_at + 1),
            false => self.view_at.checked_sub(1),
        }) else {
            return;
        };
        let Some(view) = list.get(at).cloned() else { return };
        self.view_at = at;
        self.apply_view(view, window, cx);
    }

    /// Shows `view`: its columns in place when its rows are the grid's,
    /// else the table query runs again (asking first over unsaved edits)
    /// and its columns go on when the grid arrives.
    fn apply_view(&mut self, view: TableView, window: &mut Window, cx: &mut Context<Self>) {
        let same_rows = self.current_view(cx).is_some_and(|current| current.same_rows(&view));
        if same_rows && let Some(grid) = self.grid() {
            grid.update(cx, |t, cx| apply_columns(t, &view, cx));
            cx.notify();
            return;
        }
        self.pending_view = Some(view.clone());
        self.query = view.query(self.query.limit);
        self.query_changed(window, cx);
    }

    /// The Views button at the bar's start and its list (TT7).
    pub(super) fn render_views(&mut self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let key = self.views_key()?;
        let table = self.table.as_ref()?;
        let (engine, target) = (table.engine, table.target.clone());
        let name = target.display();
        let list = views::listed(&key, cx);
        let open = self.views_open;
        let at = self.view_at;
        let limit = self.query.limit;
        let me = cx.entity().downgrade();
        let toggle = me.clone();
        let trigger = IconButton::in_bar("table-views", AppIcon::History, "Views")
            .tooltip(format!("Recent views of {name}"))
            .shortcut(Box::new(jnana_ui::actions::PreviousView), Some(jnana_ui::actions::TABLE_CONTEXT))
            .expanded(open);
        Some(
            Popover::new("table-views-popover")
                .anchor(Anchor::TopLeft)
                .open(open)
                .on_open_change(move |open, _, cx| {
                    _ = toggle.update(cx, |this, cx| {
                        this.views_open = *open;
                        cx.notify();
                    });
                })
                .trigger(trigger)
                .content(move |_, _, cx| {
            let theme = cx.theme().clone();
            let now = chrono::Local::now();
            let only = list.len() <= 1;
            let rows = list.iter().enumerate().map(|(ix, view)| {
                let sql = jnana_db::sql::table_query(engine, &target, &view.query(limit));
                let me = me.clone();
                ViewRow::new(("table-view", ix), view.summary(), sql)
                    .time(views::ago(view.shown_at, now))
                    .current(ix == at)
                    .on_click(move |_, window, cx| {
                        _ = me.update(cx, |this, cx| this.show_view(ix, window, cx));
                    })
                    .into_any_element()
            });
            let mut footer = ViewsFooter::new();
            if at + 1 < list.len() {
                let me = me.clone();
                footer = footer.previous(move |_, window, cx| {
                    _ = me.update(cx, |this, cx| this.step_view(true, window, cx));
                });
            }
            if at > 0 {
                let me = me.clone();
                footer = footer.next(move |_, window, cx| {
                    _ = me.update(cx, |this, cx| this.step_view(false, window, cx));
                });
            }
            v_flex()
                .id("table-views-list")
                .w(rems(26.))
                .max_h(rems(28.))
                .overflow_y_scroll()
                .text_color(theme.foreground)
                .child(ViewsHeading::new(name.clone()).only_current(only))
                .children(rows)
                .when(only, |d| d.child(gpui_kit::div().px_3().py_2().text_xs().text_color(theme.muted_foreground).child(NO_OTHER_VIEWS)))
                .child(footer)
                })
                .into_any_element(),
        )
    }
}
