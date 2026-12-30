//! The grid's rows: the fetched cells and the view order over them (append,
//! replace, sort, the local filter), reading a value or a row back out, find
//! in the shown cells, and the rows picked with Shift and Ctrl/⌘ clicks.
//!
//! Not here: which columns show and how wide ([`super::columns`]), typing
//! into cells (`editing`), drawing a row (`delegate`).

use super::*;

/// While rows arrive, a sort or an open Find is redone no oftener.
const RESORT_EVERY: std::time::Duration = std::time::Duration::from_millis(500);

/// Puts the data rows of `order` in the order `sort` says; `None` and
/// [`ColumnSort::Default`] are the server's.
pub(super) fn sorted(cells: &[Option<Box<str>>], columns: &[jnana_db::Column], order: &mut [usize], sort: Option<(usize, ColumnSort)>) {
    let n = columns.len();
    let at = |row: usize, col: usize| cells.get(row * n + col).and_then(|c| c.as_deref());
    match sort {
        None | Some((_, ColumnSort::Default)) => order.sort_unstable(),
        Some((col, direction)) => {
            let kind = columns[col].kind;
            match direction {
                ColumnSort::Descending => order.sort_by(|a, b| compare_cells(at(*b, col), at(*a, col), kind)),
                _ => order.sort_by(|a, b| compare_cells(at(*a, col), at(*b, col), kind)),
            }
            // A stand-in is no value to order by: after all the others,
            // either way up.
            order.sort_by_key(|&r| at(r, col).is_some_and(jnana_db::is_stand_in));
        }
    }
}

/// Fills `find` with the matches among the data rows of `order`, in the
/// columns of `view`.
pub(super) fn find_in(cells: &[Option<Box<str>>], columns: &[jnana_db::Column], order: &[usize], view: &[usize], find: &mut FindMatches) {
    let n = columns.len();
    let (mut hits, mut unshown) = (Vec::new(), 0);
    for &r in order {
        for &c in view {
            let value = cells.get(r * n + c).and_then(|v| v.as_deref());
            // A marker is not searched as the value.
            if crate::formats::unshown(&columns[c], value) {
                unshown += 1;
            } else if find.matches(value) {
                hits.push((r, c));
            }
        }
    }
    find.set_hits(hits);
    find.set_unsearched(unshown);
}

impl ResultsGrid {
    /// The rows shown (fetched rows the local filter keeps).
    pub fn row_count(&self) -> usize {
        self.order.len()
    }

    /// Every fetched row, whatever the local filter shows (the rows added in
    /// edit mode are not fetched ones).
    pub fn fetched_rows(&self) -> usize {
        (self.cells.len() / self.columns.len().max(1)).saturating_sub(self.added.len())
    }

    /// A result without columns (`SELECT FROM …`) has `rows` rows: its
    /// cells are then one `None` a row, as [`ResultSet`] keeps them. Nothing
    /// for a result with columns.
    pub(crate) fn set_bare_rows(&mut self, rows: usize) {
        if !self.columns.is_empty() {
            return;
        }
        self.cells = Arc::new(vec![None; rows]);
        self.compact.get_or_insert(rows > COMPACT_OVER);
        self.rebuild_order(false);
    }

    /// Whether a local filter hides rows of this grid, or could.
    pub(crate) fn is_filtered(&self) -> bool {
        self.local.as_ref().is_some_and(|q| !q.filters.is_empty())
    }

    pub fn truncated(&self) -> bool {
        self.truncated
    }

    /// The table size the rows are drawn at.
    pub(crate) fn row_size(&self) -> Size {
        if self.compact == Some(true) { COMPACT_ROW } else { Size::Small }
    }

    /// For a host that says how tall the rows are (a block's grid).
    pub(crate) fn set_compact(&mut self, compact: bool) {
        self.compact = Some(compact);
    }

    pub(crate) fn fetch(&self) -> Fetch {
        self.fetch
    }

    pub(crate) fn set_fetch(&mut self, fetch: Fetch) {
        self.fetch = fetch;
    }

    pub fn columns(&self) -> &[jnana_db::Column] {
        &self.columns
    }

    pub fn column_names(&self) -> impl Iterator<Item = &str> {
        self.columns.iter().map(|c| c.name.as_str())
    }

    /// The data column named `name`.
    pub fn column_index(&self, name: &str) -> Option<usize> {
        self.columns.iter().position(|c| c.name == name)
    }

    /// Appends rows fetched after the first batch (row-major, one cell per
    /// column). The current sort and filter stay applied. Call `cx.notify()`
    /// on the table afterwards, not `refresh`, so scroll position and
    /// selection stay.
    pub fn append_rows(&mut self, cells: Vec<Option<Box<str>>>, truncated: bool) {
        self.append(cells, truncated, false);
    }

    /// Rows still arriving: a sort or an open Find is redone at most twice a
    /// second, and once more when the fetch ends ([`Self::catch_up`]).
    pub(crate) fn arrived(&mut self, cells: Vec<Option<Box<str>>>) {
        self.append(cells, false, true);
    }

    /// The sort and find that waited while rows arrived.
    pub(crate) fn catch_up(&mut self) {
        if !std::mem::take(&mut self.behind) {
            return;
        }
        if self.is_filtered() {
            return self.rebuild_order(false);
        }
        if let Some((col, sort)) = self.sort {
            self.apply_sort(col, sort);
        }
        self.refresh_find();
    }

    fn append(&mut self, cells: Vec<Option<Box<str>>>, truncated: bool, arriving: bool) {
        let n = self.columns.len().max(1);
        let first = self.cells.len() / n;
        let cells = self.claim_off(cells);
        let cells = self.without_held(cells);
        self.note_temporal_rows(&cells);
        Arc::make_mut(&mut self.cells).extend(cells);
        let last = self.cells.len() / n;
        if self.compact.is_none() && last > 0 {
            self.compact = Some(last > COMPACT_OVER);
        }
        self.truncated = truncated;
        let costly = self.sort.is_some() || self.find.is_some();
        let wait = arriving && costly && self.reordered_at.is_some_and(|at| at.elapsed() < RESORT_EVERY);
        if self.is_filtered() {
            // Filtered rows come into view with the next pass.
            if wait {
                self.behind = true;
                return;
            }
            self.behind = false;
            self.reordered_at = costly.then(std::time::Instant::now);
            return self.rebuild_order(false);
        }
        Arc::make_mut(&mut self.order).extend(first..last);
        self.added_last();
        self.revision += 1;
        if wait {
            self.behind = true;
            return;
        }
        self.behind = false;
        self.reordered_at = costly.then(std::time::Instant::now);
        if let Some((col, sort)) = self.sort {
            self.apply_sort(col, sort);
        }
        self.refresh_find();
    }

    /// [`Self::append_rows`] for rows still arriving. Under a sort of the
    /// fetched rows they slot in, so the chosen row or cell goes with its
    /// data; nothing scrolls.
    pub(crate) fn add_arrived(table: &mut TableState<Self>, cells: Vec<Option<Box<str>>>, cx: &mut Context<TableState<Self>>) {
        Self::keeping_selection(table, cx, |grid| grid.arrived(cells));
    }

    /// Replaces every row (a statement fetched again with a larger row
    /// limit); the sort, filter, pins and widths stay.
    pub fn replace_rows(&mut self, cells: Vec<Option<Box<str>>>, truncated: bool) {
        self.fetch = Fetch::Whole;
        self.saved = Default::default();
        self.added = Default::default();
        self.note_temporal_rows(&cells);
        self.cells = Arc::new(cells);
        self.truncated = truncated;
        self.picked.clear();
        self.unticked = None;
        self.rebuild_order(false);
    }

    pub fn set_truncated(&mut self, truncated: bool) {
        self.truncated = truncated;
    }

    /// Re-fits column widths to the rows now present (after the first chunk
    /// of a streamed result). Call `refresh` on the table to apply them.
    pub fn fit_to_sample(&mut self, window: &mut Window, cx: &App) {
        self.size_columns(window, cx);
    }

    /// Header click without a handler: ascending, then descending, then the
    /// server's order.
    pub fn cycle_sort(&mut self, c: usize) {
        let next = self.next_sort(c);
        self.sort = (next != ColumnSort::Default).then_some((c, next));
        self.apply_sort(c, next);
        self.refresh_find();
    }

    /// What a click on data column `c`'s header makes the sort.
    pub(super) fn next_sort(&self, c: usize) -> ColumnSort {
        match self.sort {
            Some((s, ColumnSort::Ascending)) if s == c => ColumnSort::Descending,
            Some((s, ColumnSort::Descending)) if s == c => ColumnSort::Default,
            _ => ColumnSort::Ascending,
        }
    }

    /// The sort shown on data column `c`: `Some(true)` descending.
    pub fn sort_of(&self, c: usize) -> Option<bool> {
        if let Some((s, desc)) = self.server_sort {
            return (s == c).then_some(desc);
        }
        match self.sort {
            Some((s, ColumnSort::Ascending)) if s == c => Some(false),
            Some((s, ColumnSort::Descending)) if s == c => Some(true),
            _ => None,
        }
    }

    /// Marks the sort the server applied (a table query's ORDER BY).
    pub fn set_server_sort(&mut self, sort: Option<(usize, bool)>) {
        self.server_sort = sort;
    }

    /// Filters and sorts the fetched rows locally (a regular tab's query
    /// bar); `None` shows them all in the server's order.
    pub fn set_local_query(&mut self, query: Option<TableQuery>) {
        self.take_local_query(query);
        self.rebuild_order(false);
    }

    pub(super) fn take_local_query(&mut self, query: Option<TableQuery>) {
        self.sort = query.as_ref().and_then(|q| q.sorts.first()).and_then(|(name, desc)| {
            let c = self.column_index(name)?;
            Some((c, if *desc { ColumnSort::Descending } else { ColumnSort::Ascending }))
        });
        self.local = query.filter(|q| q.is_refined());
    }

    /// The rows the filter keeps; sorted and searched too unless `later`.
    pub(super) fn rebuild_order(&mut self, later: bool) {
        let total = self.cells.len() / self.columns.len().max(1);
        let filters: Vec<(usize, &jnana_db::sql::Filter)> = self
            .local
            .iter()
            .flat_map(|q| q.filters.iter())
            .filter_map(|f| Some((self.column_index(&f.column)?, f)))
            .collect();
        let any = self.local.as_ref().is_some_and(|q| q.any);
        let n = self.columns.len();
        let cells = &self.cells;
        let columns = &self.columns;
        let unshown = |r: usize, c: usize| crate::formats::unshown(&columns[c], cells[r * n + c].as_deref());
        let keep = |r: usize| {
            if filters.is_empty() {
                return true;
            }
            let test = |(c, f): &(usize, &jnana_db::sql::Filter)| match unshown(r, *c) {
                // A value that could not be shown is there, and is nothing
                // else that can be told of it.
                true => f.op == jnana_db::sql::FilterOp::IsNotNull,
                false => crate::table_query::local_match(f, cells[r * n + c].as_deref()),
            };
            if any { filters.iter().any(test) } else { filters.iter().all(test) }
        };
        let order: Vec<usize> = (0..total).filter(|r| keep(*r)).collect();
        let uncompared = (0..total).filter(|&r| !keep(r) && filters.iter().any(|(c, _)| unshown(r, *c))).count();
        self.uncompared = uncompared;
        self.order = Arc::new(order);
        self.revision += 1;
        if later {
            return;
        }
        if let Some((col, sort)) = self.sort {
            self.apply_sort(col, sort);
        }
        self.refresh_find();
    }

    pub(super) fn apply_sort(&mut self, col: usize, sort: ColumnSort) {
        self.revision += 1;
        self.unsorted = false;
        #[cfg(test)]
        {
            self.sorts_done += 1;
        }
        sorted(&self.cells, &self.columns, Arc::make_mut(&mut self.order).as_mut_slice(), Some((col, sort)));
        self.added_last();
    }

    /// The value at a view row and a data column (not counting the leading
    /// columns). New rows have no value here.
    pub fn value(&self, row: usize, col: usize) -> Option<&str> {
        let data_row = *self.order.get(row)?;
        self.cell(data_row, col)
    }

    /// The fetched value at a data row and a data column.
    pub fn cell(&self, data_row: usize, col: usize) -> Option<&str> {
        self.cells.get(data_row * self.columns.len() + col).and_then(|c| c.as_deref())
    }

    /// The data row shown at view row `row`; `None` for a new row.
    pub fn data_row(&self, row: usize) -> Option<usize> {
        self.order.get(row).copied()
    }

    /// The view row a data row is shown at; `None` when the local filter
    /// hides it.
    pub fn view_row(&self, data_row: usize) -> Option<usize> {
        self.order.iter().position(|r| *r == data_row)
    }

    /// The value at a view row and data column as the grid shows it: a typed
    /// value over the row's.
    pub fn shown_value(&self, row: usize, col: usize) -> Option<String> {
        let data_row = *self.order.get(row)?;
        self.current_value(data_row, col)
    }

    /// How many of view row `row`'s values (data column `col`'s, or all of
    /// them) are stand-ins: the values could not be shown.
    pub fn unshown_in(&self, row: usize, col: Option<usize>) -> usize {
        (0..self.columns.len())
            .filter(|c| col.is_none_or(|col| col == *c))
            .filter(|&c| crate::formats::unshown(&self.columns[c], self.shown_value(row, c).as_deref()))
            .count()
    }

    /// Whether `text` in data column `c` is a stand-in, not a value.
    pub fn is_marker(&self, c: usize, text: &str) -> bool {
        self.columns.get(c).is_some_and(|column| crate::formats::unshown(column, Some(text)))
    }

    /// How many of column `c`'s copied values could not be shown.
    pub(crate) fn column_unshown(&self, c: usize) -> usize {
        let struck = self.struck_rows();
        (0..self.row_count())
            .filter(|&r| self.data_row(r).is_none_or(|d| !struck.contains(&d)))
            .map(|r| self.unshown_in(r, Some(c)))
            .sum()
    }

    /// Fetched rows the local filter hides that it could not compare: a
    /// value it filters on could not be shown.
    pub(crate) fn uncompared(&self) -> usize {
        self.uncompared
    }

    /// The leading table columns: the row numbers, and in edit mode the
    /// checkboxes.
    pub fn lead(&self) -> usize {
        if self.edit.is_some() { 2 } else { 1 }
    }

    /// The data column behind a table column, `None` for a leading column.
    pub fn data_col(&self, table_col: usize) -> Option<usize> {
        table_col.checked_sub(self.lead()).and_then(|ix| self.view.get(ix).copied())
    }

    /// The table column showing data column `c` (`None` while it is hidden).
    pub fn table_col(&self, c: usize) -> Option<usize> {
        self.view.iter().position(|v| *v == c).map(|ix| ix + self.lead())
    }

    /// A view row as tab-separated text, in the server's column order, as the
    /// grid shows it.
    pub fn row_tsv(&self, row: usize) -> String {
        let values: Vec<Option<String>> = (0..self.columns.len()).map(|c| self.shown_value(row, c)).collect();
        tsv_row(values.iter().map(Option::as_deref))
    }

    /// The column names as tab-separated text.
    pub fn header_tsv(&self) -> String {
        tsv_row(self.columns.iter().map(|c| Some(c.name.as_str())))
    }

    /// The rows in the order shown, shared rather than copied, so an export
    /// can be written off the UI thread. A later sort or append copies on write.
    /// Values typed and not yet run are in them, as the grid shows them (only
    /// then are the cells copied).
    pub fn export_rows(&self) -> ResultRows {
        let n = self.columns.len();
        let mut cells = self.cells.clone();
        for ((row, col), mark) in self.marked_cells() {
            if let Some(typed) = &mark.typed
                && let Some(cell) = Arc::make_mut(&mut cells).get_mut(row * n + col)
            {
                *cell = typed.as_deref().map(Box::from);
            }
        }
        ResultRows::new(self.columns.clone(), cells, self.order.clone())
    }

    /// The data rows a delete struck: shown, and left out of what is copied
    /// or exported.
    pub(crate) fn struck_rows(&self) -> BTreeSet<usize> {
        let Some(edit) = &self.edit else { return BTreeSet::new() };
        edit.row_marks.iter().filter(|(_, m)| m.delete.is_some()).map(|(r, _)| *r).chain(edit.gone.iter().copied()).collect()
    }

    /// The rows shown, not struck, that hold something not committed.
    pub(crate) fn uncommitted_rows(&self) -> usize {
        let struck = self.struck_rows();
        let rows: BTreeSet<usize> = self
            .marked_cells()
            .map(|((row, _), _)| row)
            .chain(self.order.iter().copied().filter(|r| self.is_new(*r)))
            .filter(|r| !struck.contains(r))
            .collect();
        rows.len()
    }

    /// Changes whenever the rows or their order do.
    pub fn revision(&self) -> u64 {
        self.revision
    }

    /// A data column's values in the order shown, one per line (NULL as an
    /// empty line), as "Copy column" puts them on the clipboard; struck rows
    /// are left out.
    pub fn column_text(&self, c: usize) -> String {
        let struck = self.struck_rows();
        (0..self.row_count())
            .filter(|&r| self.data_row(r).is_none_or(|d| !struck.contains(&d)))
            .map(|r| self.shown_value(r, c).map(|v| jnana_db::stand_in_words(&v).to_string()).unwrap_or_default())
            .collect::<Vec<_>>()
            .join("\n")
    }

    pub fn column_name(&self, c: usize) -> Option<&str> {
        self.columns.get(c).map(|col| col.name.as_str())
    }

    // -- Find ------------------------------------------------------------------

    /// Finds `query` in the shown cells (case-insensitive); `None` or an
    /// empty query ends find.
    pub fn set_find(&mut self, query: Option<&str>) {
        self.find = query.filter(|q| !q.is_empty()).map(|q| {
            let mut m = FindMatches::new(q);
            if let Some(old) = &self.find
                && old.needle() == m.needle()
            {
                m = old.clone();
            }
            m
        });
        self.refresh_find();
    }

    pub fn find_matches(&self) -> Option<&FindMatches> {
        self.find.as_ref()
    }

    pub(super) fn refresh_find(&mut self) {
        let Some(mut find) = self.find.take() else { return };
        find_in(&self.cells, &self.columns, &self.order, &self.view, &mut find);
        self.find = Some(find);
    }

    /// Moves to the next (or previous) match; returns its view row and table
    /// column, to select and scroll to.
    pub fn find_step(&mut self, forward: bool) -> Option<(usize, usize)> {
        let (r, c) = self.find.as_mut()?.step(forward)?;
        self.view_cell(r, c)
    }

    /// The current match's view row and table column.
    pub fn find_current(&self) -> Option<(usize, usize)> {
        let (r, c) = self.find.as_ref()?.current()?;
        self.view_cell(r, c)
    }

    fn view_cell(&self, data_row: usize, c: usize) -> Option<(usize, usize)> {
        Some((self.order.iter().position(|x| *x == data_row)?, self.table_col(c)?))
    }

    // -- Multi-row selection -------------------------------------------------

    /// The view rows picked with Shift or Ctrl/⌘ clicks, in the order shown.
    pub fn picked_rows(&self) -> Vec<usize> {
        if self.picked.is_empty() {
            return Vec::new();
        }
        self.order.iter().enumerate().filter(|(_, r)| self.picked.contains(r)).map(|(ix, _)| ix).collect()
    }

    pub fn has_picked_rows(&self) -> bool {
        !self.picked.is_empty()
    }

    /// Whether view row `row` is one of the picked rows.
    pub fn is_picked(&self, row: usize) -> bool {
        self.order.get(row).is_some_and(|r| self.picked.contains(r))
    }

    pub fn clear_picked(&mut self) {
        self.picked.clear();
    }

    /// A left click on view row `row`: a plain click starts over from it,
    /// Shift extends from the last row clicked, Ctrl/⌘ adds or removes it.
    pub fn click_row(&mut self, row: usize, extend: bool, toggle: bool) {
        let Some(&data_row) = self.order.get(row) else { return };
        if extend {
            let from = self
                .anchor
                .and_then(|a| self.order.iter().position(|r| *r == a))
                .unwrap_or(row);
            let (lo, hi) = if from <= row { (from, row) } else { (row, from) };
            if !toggle {
                self.picked.clear();
            }
            self.picked.extend(self.order[lo..=hi].iter().copied());
            if self.anchor.is_none() {
                self.anchor = Some(data_row);
            }
        } else if toggle {
            // The row clicked before counts as picked when Ctrl/⌘ adds to it.
            if self.picked.is_empty()
                && let Some(anchor) = self.anchor
                && anchor != data_row
            {
                self.picked.insert(anchor);
            }
            if !self.picked.remove(&data_row) {
                self.picked.insert(data_row);
            }
            self.anchor = Some(data_row);
        } else {
            self.unticked = Some((data_row, std::mem::take(&mut self.picked)));
            self.anchor = Some(data_row);
        }
    }

    // -- Edit mode's checkboxes ----------------------------------------------

    /// Whether data row `row` has a checkbox: a row that can be deleted.
    pub(crate) fn can_tick(&self, row: usize) -> bool {
        self.is_editing() && !self.is_new(row) && !self.is_gone(row) && self.row_mark(row).is_none_or(|m| m.delete.is_none())
    }

    /// A click on the checkbox of data row `row`. The row's own click, which
    /// came first, cleared the others: they come back.
    pub fn toggle_tick(&mut self, row: usize) {
        if let Some((clicked, before)) = self.unticked.take()
            && clicked == row
        {
            self.picked = before;
        }
        if !self.picked.remove(&row) {
            self.picked.insert(row);
        }
        self.anchor = Some(row);
    }

    /// Whether every row that can be ticked is.
    pub(super) fn all_ticked(&self) -> bool {
        !self.picked.is_empty() && self.picked.len() >= self.order.len().saturating_sub(self.untickable())
    }

    /// The header's checkbox: every row that can be ticked, or none.
    pub fn tick_all(&mut self, on: bool) {
        self.unticked = None;
        self.picked = match on {
            true => self.order.iter().copied().filter(|r| self.can_tick(*r)).collect(),
            false => BTreeSet::new(),
        };
    }

    /// The data rows ticked (or picked with Shift and Ctrl/⌘).
    pub(crate) fn ticked(&self) -> Vec<usize> {
        self.picked.iter().copied().collect()
    }

    pub(crate) fn ticked_count(&self) -> usize {
        self.picked.len()
    }
}
