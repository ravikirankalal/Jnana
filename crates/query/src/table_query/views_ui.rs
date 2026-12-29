//! Recent views in the table query bar (phase 22, Q22-5, TT7 and TT8): the
//! Views button at the bar's start opens the table's last views, newest
//! first; one shows again with a click, ⌥⌘[ and ⌥⌘] step back and forward.
//! A view whose rows differ from the grid's runs the table query again (open
//! changes follow their rows, as with every change of the bar); one that
//! differs only in its columns changes them in place.
//!
//! What is recorded: a finished load of a new filter, sort or group goes to
//! the top; pinning or hiding changes the top entry in place (see
//! [`crate::views`]).
//!
//! Not here: what a view holds and where it is kept (`crate::views`), the
//! run itself (`query_bar`).

use gpui_kit::component::popover::Popover;
use gpui_kit::component::{ActiveTheme as _, v_flex};
use gpui_kit::{
    AnyElement, Anchor, App, AppContext as _, Context, Entity, InteractiveElement as _, IntoElement, ParentElement as _, StatefulInteractiveElement as _,
    Styled as _, Window, prelude::FluentBuilder as _, rems,
};
use gpui_kit::component::table::TableState;
use jnana_ui::{AppIcon, IconButton, NO_OTHER_VIEWS, ViewRow, ViewsFooter, ViewsHeading};

use super::ResultsControls;
use crate::grid::ResultsGrid;
use crate::views::{self, TableView};

/// The grid's columns as a view keeps them: pinned (in pin order), hidden
/// and the moved order (empty: the server's), by name.
fn grid_columns(grid: &ResultsGrid) -> (Vec<String>, Vec<String>, Vec<String>) {
    let name = |c: &usize| grid.columns().get(*c).map(|col| col.name.clone());
    let pinned = grid.pinned_columns().iter().filter_map(name).collect();
    let hidden = grid.hidden_columns().iter().filter_map(name).collect();
    let order = grid.moved_columns().map(|m| m.iter().filter_map(name).collect()).unwrap_or_default();
    (pinned, hidden, order)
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
        let order: Vec<usize> = view.order.iter().filter_map(|name| index(grid, name)).collect();
        grid.set_moved_columns((!order.is_empty()).then_some(order));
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
        let (pinned, hidden, order) = grid_columns(grid.read(cx).delegate());
        Some(TableView::new(&self.applied, self.applied.group.clone(), pinned, hidden, order))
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
        // A landing would fill the list's ten places: it is a view once its
        // filters are changed.
        if self.landed.as_ref().is_some_and(|filters| *filters == self.applied.filters) {
            return;
        }
        self.landed = None;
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
                    top.order = current.order.clone();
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
        self.views_menu = None;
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
    /// else the table query runs again and its columns go on when the grid
    /// arrives.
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

    /// Opens or closes the Views list; open, the keyboard is in it on the
    /// view on show.
    fn set_views_open(&mut self, open: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.views_open = open;
        if open {
            let me = cx.entity().downgrade();
            let at = self.view_at;
            let menu = cx.new(|cx| ViewsMenu { controls: me, selected: at, focus: cx.focus_handle() });
            menu.read(cx).focus.clone().focus(window, cx);
            self.views_menu = Some(menu);
        } else {
            self.views_menu = None;
        }
        cx.notify();
    }

    /// The Views button at the bar's start and its list (TT7).
    pub(super) fn render_views(&mut self, cx: &mut Context<Self>) -> Option<AnyElement> {
        self.views_key()?;
        let name = self.table.as_ref()?.target.display();
        let open = self.views_open && self.views_menu.is_some();
        let toggle = cx.entity().downgrade();
        let menu = self.views_menu.clone();
        let trigger = IconButton::in_bar("table-views", AppIcon::History, "Views")
            .tooltip(format!("Recent views of {name}"))
            .shortcut(Box::new(jnana_ui::actions::PreviousView), Some(jnana_ui::actions::TABLE_CONTEXT))
            .expanded(open);
        Some(
            Popover::new("table-views-popover")
                .anchor(Anchor::TopLeft)
                .open(open)
                .on_open_change(move |open, window, cx| {
                    _ = toggle.update(cx, |this, cx| this.set_views_open(*open, window, cx));
                })
                .trigger(trigger)
                .content(move |_, _, _| match &menu {
                    Some(menu) => menu.clone().into_any_element(),
                    None => gpui_kit::div().into_any_element(),
                })
                .into_any_element(),
        )
    }
}

/// The Views list: ↑ ↓ move between views, Enter shows one, Esc closes
/// (as the app's other menus).
pub struct ViewsMenu {
    controls: gpui_kit::WeakEntity<ResultsControls>,
    selected: usize,
    focus: gpui_kit::FocusHandle,
}

impl gpui_kit::Focusable for ViewsMenu {
    fn focus_handle(&self, _: &App) -> gpui_kit::FocusHandle {
        self.focus.clone()
    }
}

impl ViewsMenu {
    fn close(&self, window: &mut Window, cx: &mut Context<Self>) {
        let controls = self.controls.clone();
        window.defer(cx, move |window, cx| {
            _ = controls.update(cx, |this, cx| this.set_views_open(false, window, cx));
        });
    }

    fn show(&self, ix: usize, window: &mut Window, cx: &mut Context<Self>) {
        let controls = self.controls.clone();
        window.defer(cx, move |window, cx| {
            _ = controls.update(cx, |this, cx| this.show_view(ix, window, cx));
        });
    }

    fn on_key(&mut self, event: &gpui_kit::KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let count = self.controls.upgrade().and_then(|c| c.read(cx).views_key()).map_or(0, |key| views::listed(&key, cx).len());
        match event.keystroke.key.as_str() {
            "up" if count > 0 => self.selected = self.selected.checked_sub(1).unwrap_or(count - 1),
            "down" if count > 0 => self.selected = if self.selected + 1 >= count { 0 } else { self.selected + 1 },
            "enter" | "space" => self.show(self.selected, window, cx),
            "escape" => self.close(window, cx),
            _ => return,
        }
        cx.stop_propagation();
        cx.notify();
    }
}

impl gpui_kit::Render for ViewsMenu {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let Some(controls) = self.controls.upgrade() else { return gpui_kit::div().into_any_element() };
        let (key, table, at, limit, style) = {
            let c = controls.read(cx);
            (c.views_key(), c.table.as_ref().map(|t| (t.engine, t.target.clone())), c.view_at, c.query.limit, c.literal_style(cx))
        };
        let (Some(key), Some((engine, target))) = (key, table) else { return gpui_kit::div().into_any_element() };
        let list = views::listed(&key, cx);
        let now = chrono::Local::now();
        let only = list.len() <= 1;
        let me = cx.entity().downgrade();
        let rows: Vec<AnyElement> = list
            .iter()
            .enumerate()
            .map(|(ix, view)| {
                let sql = jnana_db::sql::table_query(engine, &target, &jnana_db::sql::TableQuery { style, ..view.query(limit) });
                let me = me.clone();
                ViewRow::new(("table-view", ix), view.summary(), sql)
                    .time(views::ago(view.shown_at, now))
                    .current(ix == at)
                    .selected(ix == self.selected)
                    .on_click(move |_, window, cx| {
                        _ = me.update(cx, |this, cx| this.show(ix, window, cx));
                    })
                    .into_any_element()
            })
            .collect();
        let mut footer = ViewsFooter::new();
        if at + 1 < list.len() {
            let controls = self.controls.clone();
            footer = footer.previous(move |_, window, cx| {
                _ = controls.update(cx, |this, cx| this.step_view(true, window, cx));
            });
        }
        if at > 0 {
            let controls = self.controls.clone();
            footer = footer.next(move |_, window, cx| {
                _ = controls.update(cx, |this, cx| this.step_view(false, window, cx));
            });
        }
        v_flex()
            .id("table-views-list")
            .key_context("ViewsMenu")
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::on_key))
            // Esc closes the list, never cancels the tab's run behind it.
            .on_action(cx.listener(|this, _: &jnana_ui::actions::CancelRun, window, cx| this.close(window, cx)))
            .w(rems(26.))
            .max_h(rems(28.))
            .overflow_y_scroll()
            .text_color(theme.foreground)
            .child(ViewsHeading::new(target.display()).only_current(only))
            .children(rows)
            .when(only, |d| d.child(gpui_kit::div().px_3().py_2().text_xs().text_color(theme.muted_foreground).child(NO_OTHER_VIEWS)))
            .child(footer)
            .into_any_element()
    }
}
