//! The sort and find of a result: at once while it is small, worked out off
//! the window's thread when it is large, the grid usable meanwhile and a newer
//! request replacing the older one.
//!
//! Not here: what a sort or a match is (`rows`, `crate::find`).

use std::sync::Arc;
use std::time::Duration;

use gpui_kit::Context;
use gpui_kit::component::table::{ColumnSort, TableState};
use jnana_db::sql::TableQuery;

use super::rows::{find_in, sorted};
use super::{Fetch, ResultsGrid};
use crate::find::FindMatches;

/// A result with more rows than this is sorted and searched in the background.
pub(crate) const BACKGROUND_ROWS: usize = 50_000;
/// After a key typed into Find, before a large result is searched.
const TYPING_PAUSE: Duration = Duration::from_millis(150);

/// What one background pass starts from: the grid's rows, shared.
struct Pass {
    cells: Arc<Vec<Option<Box<str>>>>,
    order: Arc<Vec<usize>>,
    columns: Vec<jnana_db::Column>,
    view: Vec<usize>,
    resort: bool,
    sort: Option<(usize, ColumnSort)>,
    find: Option<FindMatches>,
}

/// And what it made of them.
struct Done {
    cells: Arc<Vec<Option<Box<str>>>>,
    from: Arc<Vec<usize>>,
    view: Vec<usize>,
    sort: Option<(usize, ColumnSort)>,
    order: Option<Vec<usize>>,
    find: Option<FindMatches>,
}

impl Pass {
    fn run(self) -> Done {
        let order = self.resort.then(|| {
            let mut order = (*self.order).clone();
            sorted(&self.cells, &self.columns, &mut order, self.sort);
            order
        });
        let find = self.find.map(|mut find| {
            find_in(&self.cells, &self.columns, order.as_deref().unwrap_or(&self.order), &self.view, &mut find);
            find
        });
        Done { cells: self.cells, from: self.order, view: self.view, sort: self.sort, order, find }
    }
}

impl ResultsGrid {
    fn is_large(&self) -> bool {
        self.fetched_rows() > BACKGROUND_ROWS && self.fetch != Fetch::Arriving
    }

    /// Sorts data column `c` as `sort` says, as a header or its menu asks.
    pub(crate) fn choose_sort(&mut self, c: usize, sort: ColumnSort, cx: &mut Context<TableState<Self>>) {
        self.sort = (sort != ColumnSort::Default).then_some((c, sort));
        if self.is_large() {
            self.unsorted = true;
            self.later(false, cx);
        } else {
            self.apply_sort(c, sort);
            self.refresh_find();
        }
    }

    /// Ascending, then descending, then the server's order.
    pub(crate) fn cycle_sort_in(&mut self, c: usize, cx: &mut Context<TableState<Self>>) {
        let next = self.next_sort(c);
        self.choose_sort(c, next, cx);
    }

    /// [`Self::set_find`] as typed: a large result is searched after a short
    /// wait, and says nothing until then.
    pub(crate) fn search(&mut self, query: Option<&str>, cx: &mut Context<TableState<Self>>) {
        match query.filter(|q| !q.is_empty()) {
            Some(query) if self.is_large() => {
                let wanted = FindMatches::pending(query);
                if self.find.as_ref().is_some_and(|old| old.needle() == wanted.needle() && !old.is_pending()) {
                    return;
                }
                self.find = Some(wanted);
                self.later(true, cx);
            }
            query => self.set_find(query),
        }
    }

    /// [`Self::set_local_query`], sorting and searching a large result in the
    /// background (its filters apply at once).
    pub(crate) fn query_locally(&mut self, query: Option<TableQuery>, cx: &mut Context<TableState<Self>>) {
        if !self.is_large() {
            return self.set_local_query(query);
        }
        self.take_local_query(query);
        self.rebuild_order(true);
        self.unsorted = self.sort.is_some();
        if self.unsorted || self.find.is_some() {
            self.later(false, cx);
        }
    }

    /// Ends a fetch whose rows were arriving: what waited is sorted and
    /// searched now.
    pub(crate) fn end_fetch(table: &mut TableState<Self>, fetch: Fetch, cx: &mut Context<TableState<Self>>) {
        table.delegate_mut().set_fetch(fetch);
        Self::settle_arrived(table, cx);
    }

    pub(crate) fn settle_arrived(table: &mut TableState<Self>, cx: &mut Context<TableState<Self>>) {
        let grid = table.delegate_mut();
        if !grid.behind {
            return;
        }
        if grid.is_large() {
            grid.behind = false;
            if grid.is_filtered() {
                grid.rebuild_order(true);
            }
            grid.unsorted = grid.sort.is_some();
            grid.later(false, cx);
        } else {
            Self::keeping_selection(table, cx, Self::catch_up);
        }
    }

    /// Changes the order under the table: the chosen row or cell goes with its
    /// data, and nothing scrolls.
    pub(super) fn keeping_selection(table: &mut TableState<Self>, cx: &mut Context<TableState<Self>>, change: impl FnOnce(&mut Self)) {
        let grid = table.delegate();
        let cell = table.selected_cell().and_then(|(row, col)| Some((grid.data_row(row)?, col)));
        let row = table.selected_row().and_then(|row| grid.data_row(row));
        change(table.delegate_mut());
        if let Some((data, col)) = cell
            && let Some(at) = table.delegate().view_row(data)
            && table.selected_cell() != Some((at, col))
        {
            table.set_selected_cell(at, col, cx);
        }
        if let Some(data) = row
            && let Some(at) = table.delegate().view_row(data)
            && table.selected_row() != Some(at)
        {
            table.set_selected_row(at, cx);
        }
        cx.notify();
    }

    fn pass(&self) -> Pass {
        Pass {
            cells: self.cells.clone(),
            order: self.order.clone(),
            columns: self.columns.clone(),
            view: self.view.clone(),
            resort: self.unsorted,
            sort: self.sort,
            find: self.find.clone(),
        }
    }

    /// Starts a pass; dropping the older task replaces it.
    fn later(&mut self, typed: bool, cx: &mut Context<TableState<Self>>) {
        self.work = Some(cx.spawn(async move |table, cx| {
            if typed {
                cx.background_executor().timer(TYPING_PAUSE).await;
            }
            let Ok(pass) = table.update(cx, |t, _| t.delegate().pass()) else { return };
            let done = cx.background_executor().spawn(async move { pass.run() }).await;
            let _ = table.update(cx, |t, cx| Self::take(t, done, cx));
        }));
        cx.notify();
    }

    fn take(table: &mut TableState<Self>, done: Done, cx: &mut Context<TableState<Self>>) {
        let grid = table.delegate();
        let current = Arc::ptr_eq(&grid.cells, &done.cells)
            && Arc::ptr_eq(&grid.order, &done.from)
            && grid.view == done.view
            && grid.sort == done.sort
            && grid.find.as_ref().map(FindMatches::needle) == done.find.as_ref().map(FindMatches::needle);
        if !current {
            // The rows changed under it: again, from what is there now.
            if grid.unsorted || grid.find.is_some() {
                table.delegate_mut().later(false, cx);
            }
            return;
        }
        let searched_anew = grid.find.as_ref().is_some_and(FindMatches::is_pending);
        Self::keeping_selection(table, cx, |grid| {
            if let Some(order) = done.order {
                grid.order = Arc::new(order);
                grid.unsorted = false;
                grid.added_last();
                grid.revision += 1;
            }
            if let Some(find) = done.find {
                grid.find = Some(find);
            }
        });
        if searched_anew && let Some((row, col)) = table.delegate().find_current() {
            table.scroll_to_row(row, cx);
            Self::show_column(table, col, cx);
        }
    }
}
